import 'dart:convert';

import 'package:flutter/material.dart';

import 'phone_settings_dropdown.dart';

import '../bridge.dart';
import '../phone_motion.dart';
import 'phone_settings_detail.dart' show PhoneSettingsSwitch, PhoneSettingsTile;
import 'settings_form_dialog.dart';

const _routingLabels = {
  'quota_aware': 'Quota-aware',
  'ordered': 'Ordered',
  'weighted': 'Weighted',
  'round_robin': 'Round robin',
  'soonest_reset': 'Soonest reset',
};

String? poolRoutingLabel(String routing) =>
    _routingLabels[switch (routing) {
      // The list bridge currently returns the shared presentation labels.
      'Most quota left' => 'quota_aware',
      'In order' => 'ordered',
      'Weighted share' => 'weighted',
      'Take turns' => 'round_robin',
      'Soonest reset' => 'soonest_reset',
      _ => routing,
    }];

Future<bool?> createPool(
  BuildContext context,
  KantoBridge bridge,
  String machineId,
  bool Function() isCurrent,
) async {
  final data =
      jsonDecode(await bridge.poolForm(machineId)) as Map<String, dynamic>;
  if (!context.mounted ||
      !isCurrent() ||
      ModalRoute.of(context)?.isCurrent == false) {
    return null;
  }
  return showPhoneDialog<bool>(
    context: context,
    builder: (_) => Align(
      alignment: Alignment.bottomCenter,
      child: _PoolForm(bridge: bridge, machineId: machineId, data: data),
    ),
  );
}

class _PoolForm extends StatefulWidget {
  const _PoolForm({
    required this.bridge,
    required this.machineId,
    required this.data,
  });
  final KantoBridge bridge;
  final String machineId;
  final Map<String, dynamic> data;
  @override
  State<_PoolForm> createState() => _PoolFormState();
}

class _PoolFormState extends State<_PoolForm> {
  late final Map<String, dynamic> _draft =
      widget.data['draft'] as Map<String, dynamic>;
  final _controllers = <TextEditingController>[];

  Widget _text(
    Map<String, dynamic> owner,
    String key,
    String label, {
    int lines = 1,
  }) => TextFormField(
    initialValue: owner[key]?.toString() ?? '',
    decoration: InputDecoration(labelText: label),
    minLines: lines,
    maxLines: lines == 1 ? 1 : 6,
    onChanged: (value) => owner[key] = value,
  );
  Widget _number(
    Map<String, dynamic> owner,
    String key,
    String label, {
    int min = 0,
    int max = 9223372036854775807,
    bool nullable = false,
    String? unit,
  }) => TextFormField(
    initialValue: nullable && (owner[key] == null || owner[key] == 0)
        ? ''
        : '${owner[key] ?? 0}',
    keyboardType: TextInputType.number,
    decoration: InputDecoration(
      labelText: label,
      hintText: nullable ? 'No limit' : null,
      suffixText: unit,
    ),
    validator: (value) {
      if (nullable && (value ?? '').trim().isEmpty) return null;
      final number = int.tryParse(value ?? '');
      return number == null || number < min || number > max
          ? 'Enter a whole number from $min to $max.'
          : null;
    },
    onChanged: (value) {
      final number = int.tryParse(value);
      if (nullable && (value.trim().isEmpty || number == 0)) {
        owner[key] = null;
      } else if (number != null) {
        owner[key] = number;
      }
    },
  );
  Widget _select(
    Map<String, dynamic> owner,
    String key,
    String label,
    Map<String, String> options,
  ) => PhoneSettingsDropdown<String>(
    initialValue: owner[key] as String?,
    decoration: InputDecoration(labelText: label),
    items: [
      for (final option in options.entries)
        DropdownMenuItem(value: option.key, child: Text(option.value)),
    ],
    onChanged: (value) => setState(() => owner[key] = value),
  );
  Widget _check(Map<String, dynamic> owner, String key, String label) =>
      CheckboxListTile(
        contentPadding: EdgeInsets.zero,
        title: Text(label),
        value: owner[key] as bool,
        onChanged: (value) => setState(() => owner[key] = value),
      );

  Widget _switch(Map<String, dynamic> draft, String key, String label) =>
      PhoneSettingsTile(
        referenceStyle: true,
        padding: const EdgeInsets.symmetric(vertical: 9),
        title: label,
        trailing: Transform.translate(
          // Align the painted track without moving the 44-point hit area.
          offset: const Offset(5, 0),
          transformHitTests: false,
          child: PhoneSettingsSwitch(
            value: draft[key] as bool,
            onChanged: (value) => setState(() => draft[key] = value),
          ),
        ),
      );

  @override
  Widget build(BuildContext context) {
    final accounts = widget.data['accounts'] as List;
    final members = _draft['members'] as List;
    final aliases = _draft['aliases'] as List;
    return SettingsFormDialog(
      title: 'New pool',
      controllers: _controllers,
      saveLabel: 'Save pool',
      fields: [
        _text(_draft, 'label', 'Name'),
        _text(_draft, 'slug', 'Slug'),
        _text(_draft, 'description', 'Description', lines: 3),
        _switch(_draft, 'paused', 'Paused'),
        _select(_draft, 'strategy', 'Pick accounts by', _routingLabels),
        _number(_draft, 'max_alternates', 'Try other accounts', max: 2),
        _number(
          _draft['limits'] as Map<String, dynamic>,
          'concurrent_operations',
          'Requests at once',
          min: 1,
          max: 256,
        ),
        _number(
          _draft,
          'queue_deadline_seconds',
          'Max queue wait',
          unit: 'seconds',
          max: 3600,
        ),
        _number(
          _draft['limits'] as Map<String, dynamic>,
          'physical_attempts',
          'Total attempts',
          nullable: true,
        ),
        _number(
          _draft['limits'] as Map<String, dynamic>,
          'reserved_tokens',
          'Total tokens',
          nullable: true,
        ),
        _select(_draft, 'reset_policy', 'Use a saved reset', const {
          'manual_only': 'Manual only',
          'on_pool_exhaustion': 'When the pool’s quota runs out',
        }),
        const Text('Members', style: TextStyle(fontWeight: FontWeight.w600)),
        for (final raw in members) ...[
          Text('${raw['provider_id']} / ${raw['account_id']}'),
          _switch(raw as Map<String, dynamic>, 'enabled', 'On'),
          _number(raw, 'priority', 'Priority', max: 65535),
          if (_draft['strategy'] == 'weighted')
            _number(raw, 'weight', 'Weight', min: 1, max: 1000),
          TextButton(
            onPressed: () => setState(() {
              members.remove(raw);
              for (final alias in aliases) {
                (alias['targets'] as List).removeWhere(
                  (target) => target['account_id'] == raw['account_id'],
                );
              }
            }),
            child: const Text('Remove member'),
          ),
        ],
        PhoneSettingsDropdown<String>(
          key: ValueKey(members.length),
          decoration: const InputDecoration(
            labelText: 'Add an existing account',
          ),
          hint: const Text('Choose saved account'),
          items: [
            for (final account in accounts.where(
              (a) => !members.any((m) => m['account_id'] == a['id']),
            ))
              DropdownMenuItem(
                value: account['id'] as String,
                child: Text('${account['provider_id']} / ${account['label']}'),
              ),
          ],
          onChanged: (id) => setState(() {
            final account = accounts.firstWhere((a) => a['id'] == id);
            members.add(<String, dynamic>{
              'provider_id': account['provider_id'],
              'account_id': id,
              'enabled': true,
              'priority': 0,
              'weight': 1,
            });
          }),
        ),
        const Text('Missing an account? Connect it in Providers & accounts.'),
        const Text('Aliases', style: TextStyle(fontWeight: FontWeight.w600)),
        const Text(
          'List routes that serve the same model. Kanto doesn’t check this with the provider.',
        ),
        for (final raw in aliases)
          ..._alias(raw as Map<String, dynamic>, accounts, members),
        OutlinedButton(
          onPressed: () => setState(
            () => aliases.add(<String, dynamic>{
              'id': null,
              'label': '',
              'slug': '',
              'declared_identity': '',
              'targets': <dynamic>[],
              'requirements': <String, dynamic>{
                'operation': 'conversation',
                'input_tokens': 0,
                'output_tokens': 0,
                'input_modalities': <String>[],
                'output_modalities': <String>[],
                'tools': false,
                'forced_tool_choice': false,
                'reasoning': null,
              },
            }),
          ),
          child: const Text('Add alias'),
        ),
      ],
      onSave: () => widget.bridge.savePool(
        widget.machineId,
        jsonEncode({'pool_id': null, 'expected_revision': 0, 'draft': _draft}),
      ),
    );
  }

  List<Widget> _alias(Map<String, dynamic> alias, List accounts, List members) {
    final requirements = alias['requirements'] as Map<String, dynamic>;
    final targets = alias['targets'] as List;
    return [
      _text(alias, 'label', 'Alias name'),
      _text(alias, 'slug', 'Alias slug'),
      _text(alias, 'declared_identity', 'Same model and version'),
      _select(requirements, 'operation', 'Operation', const {
        'conversation': 'Conversation',
        'embeddings': 'Embedding',
        'image_generation': 'Image generation',
        'speech': 'Speech generation',
        'video_generation': 'Video generation',
        'realtime': 'Realtime',
        'transcription': 'Transcription',
      }),
      _number(requirements, 'input_tokens', 'Required input tokens'),
      _number(requirements, 'output_tokens', 'Required output tokens'),
      _check(requirements, 'tools', 'Require tools'),
      _check(requirements, 'forced_tool_choice', 'Require forced tool choice'),
      PhoneSettingsDropdown<String>(
        initialValue: requirements['reasoning'] as String? ?? 'Default',
        decoration: const InputDecoration(labelText: 'Reasoning effort'),
        items: [
          for (final value in [
            'Default',
            'None',
            'Minimal',
            'Low',
            'Medium',
            'High',
            'XHigh',
            'Max',
          ])
            DropdownMenuItem(
              value: value,
              child: Text(value == 'default' ? 'Default' : value),
            ),
        ],
        onChanged: (value) => setState(
          () => requirements['reasoning'] = value == 'Default' ? null : value,
        ),
      ),
      for (final modality in ['image', 'audio', 'video', 'file'])
        CheckboxListTile(
          contentPadding: EdgeInsets.zero,
          title: Text('Require $modality input'),
          value: (requirements['input_modalities'] as List).contains(modality),
          onChanged: (value) => setState(() {
            final list = requirements['input_modalities'] as List;
            if (value!) {
              list.add(modality);
            } else {
              list.remove(modality);
            }
          }),
        ),
      for (final target in targets) ...[
        PhoneSettingsDropdown<String>(
          initialValue: target['account_id'] as String,
          decoration: const InputDecoration(labelText: 'Account'),
          items: [
            for (final member in members)
              DropdownMenuItem(
                value: member['account_id'] as String,
                child: Text(
                  '${member['provider_id']} / ${member['account_id']}',
                ),
              ),
          ],
          onChanged: (id) => setState(() {
            final member = members.firstWhere((m) => m['account_id'] == id);
            target['account_id'] = id;
            target['provider_id'] = member['provider_id'];
            target['model_id'] = '';
          }),
        ),
        PhoneSettingsDropdown<String>(
          key: ValueKey('${identityHashCode(target)}/${target['account_id']}'),
          initialValue: target['model_id'] == ''
              ? null
              : target['model_id'] as String,
          decoration: const InputDecoration(labelText: 'Exact model'),
          items: [
            for (final model
                in (accounts.firstWhere(
                      (a) => a['id'] == target['account_id'],
                    )['models']
                    as List))
              DropdownMenuItem(
                value: model['id'] as String,
                child: Text('${model['label']} · ${model['id']}'),
              ),
          ],
          onChanged: (id) => setState(() {
            final model =
                (accounts.firstWhere(
                          (a) => a['id'] == target['account_id'],
                        )['models']
                        as List)
                    .firstWhere((m) => m['id'] == id);
            target['model_id'] = id;
            target['protocol'] = model['protocol'];
          }),
        ),
        _check(target as Map<String, dynamic>, 'enabled', 'On'),
        TextButton(
          onPressed: () => setState(() => targets.remove(target)),
          child: const Text('Remove mapping'),
        ),
      ],
      OutlinedButton(
        onPressed: members.isEmpty
            ? null
            : () => setState(() {
                final member = members.first;
                targets.add(<String, dynamic>{
                  'id': null,
                  'provider_id': member['provider_id'],
                  'account_id': member['account_id'],
                  'model_id': '',
                  'protocol': 'OpenAiResponses',
                  'enabled': true,
                  'priority': null,
                  'weight': null,
                });
              }),
        child: const Text('Add mapping'),
      ),
      TextButton(
        onPressed: () =>
            setState(() => (_draft['aliases'] as List).remove(alias)),
        child: const Text('Remove alias'),
      ),
    ];
  }
}
