import 'dart:convert';

import 'package:flutter/material.dart';

import 'phone_settings_dropdown.dart';

import '../bridge.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import 'settings_form_dialog.dart';

Future<bool?> setupConnector(
  BuildContext context,
  KantoBridge bridge,
  String machineId,
  String service,
) async {
  final bots = await bridge.listBots(machineId);
  if (!context.mounted) return null;
  return showPhoneDialog<bool>(
    context: context,
    builder: (_) => Align(
      alignment: Alignment.bottomCenter,
      child: _ConnectorSetup(
        bridge: bridge,
        machineId: machineId,
        service: service,
        bots: bots,
      ),
    ),
  );
}

class _ConnectorSetup extends StatefulWidget {
  const _ConnectorSetup({
    required this.bridge,
    required this.machineId,
    required this.service,
    required this.bots,
  });
  final KantoBridge bridge;
  final String machineId;
  final String service;
  final List<api.BotInfo> bots;
  @override
  State<_ConnectorSetup> createState() => _ConnectorSetupState();
}

class _ConnectorSetupState extends State<_ConnectorSetup> {
  late String _service = widget.service;
  final _label = TextEditingController();
  final _token = TextEditingController();
  final _appToken = TextEditingController();
  final _senders = TextEditingController();
  final _destinations =
      <
        (
          TextEditingController,
          TextEditingController,
          TextEditingController,
          bool,
        )
      >[];
  final _actions = <String>{};
  final _operationId = 'connector-${DateTime.now().microsecondsSinceEpoch}';
  String _bot = '';
  String _response = 'mention_or_direct';

  @override
  void dispose() {
    for (final destination in _destinations) {
      destination.$1.dispose();
      destination.$2.dispose();
      destination.$3.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SettingsFormDialog(
    title: 'Add connection',
    controllers: [_label, _token, _appToken, _senders],
    saveLabel: 'Save connection',
    fields: [
      PhoneSettingsDropdown<String>(
        initialValue: _service,
        decoration: const InputDecoration(labelText: 'Service'),
        items: [
          for (final item in ['telegram', 'discord', 'slack'])
            DropdownMenuItem(
              value: item,
              child: Text(item[0].toUpperCase() + item.substring(1)),
            ),
        ],
        onChanged: (value) => setState(() {
          _service = value!;
          _token.clear();
          _appToken.clear();
          if (_service == 'discord') _response = 'mention_or_direct';
        }),
      ),
      TextFormField(
        controller: _label,
        decoration: const InputDecoration(labelText: 'Connection label'),
        validator: (value) => value == null || value.trim().isEmpty
            ? 'Enter a connection label.'
            : null,
      ),
      PhoneSettingsDropdown<String>(
        initialValue: _bot,
        decoration: const InputDecoration(labelText: 'Kanto bot'),
        items: [
          const DropdownMenuItem(value: '', child: Text('Choose a bot')),
          for (final bot in widget.bots)
            DropdownMenuItem(value: bot.id, child: Text(bot.name)),
        ],
        onChanged: (value) => setState(() => _bot = value!),
        validator: (value) =>
            value == null || value.isEmpty ? 'Choose a bot.' : null,
      ),
      TextFormField(
        controller: _token,
        obscureText: true,
        enableSuggestions: false,
        autocorrect: false,
        decoration: const InputDecoration(labelText: 'Protected bot token'),
        validator: (value) =>
            value == null || value.trim().isEmpty ? 'Enter a bot token.' : null,
      ),
      if (_service == 'slack')
        TextFormField(
          controller: _appToken,
          obscureText: true,
          enableSuggestions: false,
          autocorrect: false,
          decoration: const InputDecoration(
            labelText: 'Slack app token (connections:write)',
          ),
          validator: (value) => value == null || value.trim().isEmpty
              ? 'Enter a Slack app token.'
              : null,
        ),
      const Text(
        'Tokens are never shown after saving. Empty sender or destination lists block everything.',
        style: TextStyle(fontSize: 12),
      ),
      PhoneSettingsDropdown<String>(
        key: ValueKey(_service),
        initialValue: _response,
        decoration: const InputDecoration(labelText: 'Response policy'),
        items: [
          const DropdownMenuItem(
            value: 'mention_or_direct',
            child: Text('Mention / reply to bot / direct message'),
          ),
          DropdownMenuItem(
            value: 'all_permitted',
            enabled: _service != 'discord',
            child: const Text('All allowed messages (not on Discord)'),
          ),
        ],
        onChanged: (value) => setState(() => _response = value!),
      ),
      TextFormField(
        controller: _senders,
        minLines: 2,
        maxLines: 5,
        decoration: const InputDecoration(
          labelText: 'Permitted sender IDs (one per line)',
        ),
      ),
      for (var index = 0; index < _destinations.length; index++) ...[
        TextFormField(
          controller: _destinations[index].$1,
          decoration: const InputDecoration(
            labelText: 'Source / workspace / guild ID',
          ),
        ),
        TextFormField(
          controller: _destinations[index].$2,
          decoration: const InputDecoration(
            labelText: 'Conversation / channel / chat ID',
          ),
        ),
        TextFormField(
          controller: _destinations[index].$3,
          decoration: const InputDecoration(
            labelText: 'Optional thread or forum topic ID',
          ),
        ),
        CheckboxListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Direct message'),
          value: _destinations[index].$4,
          onChanged: (value) => setState(() {
            final old = _destinations[index];
            _destinations[index] = (old.$1, old.$2, old.$3, value!);
          }),
        ),
        TextButton(
          onPressed: () => setState(() {
            final removed = _destinations.removeAt(index);
            removed.$1.dispose();
            removed.$2.dispose();
            removed.$3.dispose();
          }),
          child: const Text('Remove destination'),
        ),
      ],
      OutlinedButton(
        onPressed: () => setState(
          () => _destinations.add((
            TextEditingController(),
            TextEditingController(),
            TextEditingController(),
            false,
          )),
        ),
        child: const Text('Add allowed destination'),
      ),
      for (final action in [
        ('receive_text', 'Receive text'),
        ('send_text', 'Send text'),
        ('reply_in_thread', 'Reply in the allowed thread'),
      ])
        CheckboxListTile(
          contentPadding: EdgeInsets.zero,
          title: Text(action.$2),
          value: _actions.contains(action.$1),
          onChanged: (value) => setState(() {
            if (value!) {
              _actions.add(action.$1);
            } else {
              _actions.remove(action.$1);
            }
          }),
        ),
      const Text(
        'List exact sender IDs. Roles aren’t supported yet.',
        style: TextStyle(fontSize: 12),
      ),
    ],
    onSave: () => widget.bridge.saveConnector(
      widget.machineId,
      jsonEncode({
        'operation_id': _operationId,
        'id': null,
        'expected_revision': null,
        'draft': {
          'service': _service,
          'label': _label.text,
          'bot_id': _bot,
          'access': {
            'sender_ids': _senders.text
                .split('\n')
                .map((s) => s.trim())
                .where((s) => s.isNotEmpty)
                .toList(),
            'destinations': [
              for (final destination in _destinations)
                {
                  'source_id': destination.$1.text,
                  'conversation_id': destination.$2.text,
                  'thread_id': destination.$3.text.isEmpty
                      ? null
                      : destination.$3.text,
                  'direct': destination.$4,
                },
            ],
            'actions': _actions.toList(),
            'response_mode': _response,
          },
        },
        'replacement': {
          'bot_token': _token.text,
          'app_token': _service == 'slack' ? _appToken.text : null,
        },
      }),
    ),
  );
}
