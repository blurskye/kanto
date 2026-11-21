import 'dart:convert';

import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../phone_motion.dart';
import 'settings_icon.dart';
import 'focus_settings_dialog.dart';
import '../rust/api.dart' as api;
import 'phone_settings_detail.dart';
import 'settings_widgets.dart';
import 'settings_form_dialog.dart';

/// Safe metadata crosses the bridge; stored values are never fetched.
class SecretsPage extends StatefulWidget {
  const SecretsPage({
    super.key,
    required this.bridge,
    required this.machineId,
    this.projectId,
  });

  final KantoBridge bridge;
  final String? machineId;
  final int? projectId;

  @override
  State<SecretsPage> createState() => _SecretsPageState();
}

class _SecretsPageState extends State<SecretsPage> {
  late String? _machineId = widget.machineId;
  bool _projectScope = false;
  final _secrets = SettingsRead<List<api.SecretRow>>();

  @override
  void initState() {
    super.initState();
    _reload();
  }

  @override
  void didUpdateWidget(SecretsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _select(widget.machineId, _projectScope && widget.projectId != null);
    } else if (_projectScope && oldWidget.projectId != widget.projectId) {
      _select(_machineId, widget.projectId != null);
    }
  }

  @override
  void dispose() {
    _secrets.cancel();
    super.dispose();
  }

  void _select(String? machineId, bool project) {
    if (_machineId != machineId || _projectScope != project) {
      setState(() {
        _machineId = machineId;
        _projectScope = project;
      });
    }
    _secrets.cancel(clear: true);
    _reload();
  }

  Future<void> _reload() async {
    final machineId = _machineId;
    if (machineId == null) return;
    final bridge = widget.bridge;
    final project = _projectScope ? widget.projectId : null;
    await _secrets.load(
      () => project == null
          ? bridge.secretsList(machineId)
          : bridge.projectSecrets(machineId, project),
      () => setState(() {}),
    );
  }

  Future<void> _edit([api.SecretRow? secret]) async {
    final machineId = _machineId!;
    final bridge = widget.bridge;
    final project = _projectScope ? widget.projectId : null;
    final definition = secret == null
        ? <String, dynamic>{
            'name': '',
            'project_id': project?.toString(),
            'expires_at': null,
            'consumers': <dynamic>[],
          }
        : jsonDecode(secret.definition) as Map<String, dynamic>;
    final name = TextEditingController(text: definition['name'] as String);
    final value = TextEditingController();
    var revealed = false;
    int? expires = definition['expires_at'] as int?;
    final id = secret?.id ?? 'secret-${DateTime.now().microsecondsSinceEpoch}';
    final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
    final saved = await showPhoneSheet<bool>(
      context: context,
      builder: (_) => StatefulBuilder(
        builder: (context, update) => SettingsFormDialog(
          title: secret?.name ?? 'Add secret',
          controllers: [name, value],
          removeMessage: secret == null
              ? null
              : '${secret.name} stops being used right away.',
          onRemove: secret == null
              ? null
              : () => bridge.deleteSecret(machineId, id, secret.revision),
          onRevoke: secret == null || secret.state == 'Revoked'
              ? null
              : () => bridge.revokeSecret(machineId, id, secret.revision),
          fields: [
            TextFormField(
              controller: name,
              autofocus: true,
              decoration: const InputDecoration(
                labelText: 'Name',
                hintText: 'GITHUB_TOKEN',
              ),
              validator: (text) => text == null || text.trim().isEmpty
                  ? 'Add a name and a value.'
                  : null,
            ),
            TextFormField(
              controller: value,
              obscureText: !revealed,
              autocorrect: false,
              enableSuggestions: false,
              decoration: InputDecoration(
                labelText: secret == null ? 'Value' : 'Replace value',
                hintText: secret == null ? null : 'Saved',
              ),
              validator: (text) =>
                  secret == null && (text == null || text.isEmpty)
                  ? 'Add a name and a value.'
                  : null,
            ),
            Align(
              alignment: Alignment.centerLeft,
              child: OutlinedButton(
                onPressed: () => update(() => revealed = !revealed),
                child: Text(revealed ? 'Hide' : 'Reveal'),
              ),
            ),
            DropdownButtonFormField<int>(
              initialValue: expires ?? 0,
              decoration: const InputDecoration(labelText: 'Expires'),
              items: [
                const DropdownMenuItem(value: 0, child: Text('Never')),
                if (expires != null &&
                    ![
                      now + 30 * 86400,
                      now + 90 * 86400,
                      now + 365 * 86400,
                    ].contains(expires))
                  DropdownMenuItem(
                    value: expires,
                    child: Text(
                      DateTime.fromMillisecondsSinceEpoch(
                        expires! * 1000,
                      ).toLocal().toString(),
                    ),
                  ),
                DropdownMenuItem(
                  value: now + 30 * 86400,
                  child: const Text('In 30 days'),
                ),
                DropdownMenuItem(
                  value: now + 90 * 86400,
                  child: const Text('In 90 days'),
                ),
                DropdownMenuItem(
                  value: now + 365 * 86400,
                  child: const Text('In a year'),
                ),
              ],
              onChanged: (next) => expires = next == 0 ? null : next,
            ),
          ],
          onSave: () => bridge.saveSecret(
            machineId,
            jsonEncode({
              'id': id,
              'expected_revision': secret?.revision,
              'definition': {
                ...definition,
                'name': name.text.trim(),
                'expires_at': expires,
              },
              'replacement': value.text.isEmpty ? null : value.text,
            }),
          ),
        ),
      ),
    );

    if (saved == true &&
        mounted &&
        machineId == _machineId &&
        bridge == widget.bridge &&
        project == (_projectScope ? widget.projectId : null)) {
      await _reload();
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return PhoneSettingsDetail(
      title: 'Secrets',
      referenceStyle: true,
      surfaceColor: focusSettingsBackground(context),
      onRefresh: _reload,
      machinePicker: PhoneSettingsMachinePicker(
        bridge: widget.bridge,
        referenceStyle: true,
        fontSize: 13,
        value: _machineId,
        onChanged: (value) => _select(value, _projectScope),
      ),
      children: [
        if (_machineId == null)
          const SettingsNote('No machine is chosen.')
        else ...[
          Row(
            children: [
              Padding(
                padding: const EdgeInsets.only(left: 9, right: 28),
                child: Text(
                  'Secrets',
                  style: TextStyle(fontSize: 11, color: colors.textMuted),
                ),
              ),
              Expanded(
                child: Container(
                  padding: const EdgeInsets.all(2),
                  decoration: BoxDecoration(
                    color: colors.raised,
                    borderRadius: BorderRadius.circular(8),
                  ),
                  child: Row(
                    children: [
                      for (final (label, project) in [
                        ('Machine', false),
                        ('This project', true),
                      ])
                        Expanded(
                          child: Semantics(
                            selected: _projectScope == project,
                            child: TextButton(
                              onPressed: project && widget.projectId == null
                                  ? null
                                  : () {
                                      if (_projectScope != project) {
                                        _select(_machineId, project);
                                      }
                                    },
                              style: TextButton.styleFrom(
                                minimumSize: const Size(44, 44),
                                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 5,
                                ),
                                foregroundColor: _projectScope == project
                                    ? colors.textPrimary
                                    : colors.textMuted,
                                backgroundColor: _projectScope == project
                                    ? colors.selected
                                    : Colors.transparent,
                                shape: RoundedRectangleBorder(
                                  borderRadius: BorderRadius.circular(8),
                                ),
                                textStyle: const TextStyle(
                                  fontFamily: 'Phone Sans',
                                  fontSize: 13,
                                  letterSpacing: 0,
                                ),
                              ),
                              child: Text(label, maxLines: 1),
                            ),
                          ),
                        ),
                    ],
                  ),
                ),
              ),
              const SizedBox(width: 8),
              OutlinedButton(
                onPressed: () => _edit(),
                child: const Text('+ Add secret'),
              ),
            ],
          ),
          const SizedBox(height: 16),
          if (_secrets.value case final secrets?)
            PhoneSettingsCard(
              children: [
                if (secrets.isEmpty) const PhoneSettingsEmpty('No secrets yet'),
                for (final secret in secrets)
                  PhoneSettingsTile(
                    title: secret.name,
                    subtitle: switch (secret.state) {
                      'Expired' => 'Expired',
                      'Revoked' => 'Revoked',
                      _ => null,
                    },
                    iconWidget: const SettingsIcon('Secrets'),
                    referenceStyle: true,
                    onTap: () => _edit(secret),
                  ),
              ],
            ),
        ],
      ],
    );
  }
}
