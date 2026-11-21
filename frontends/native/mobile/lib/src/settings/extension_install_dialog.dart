import 'dart:convert';

import 'package:flutter/material.dart';

import 'phone_settings_dropdown.dart';

import '../bridge.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import 'phone_settings_detail.dart';
import 'settings_form_dialog.dart';

Future<bool?> addExtension(
  BuildContext context,
  KantoBridge bridge,
  String machineId,
) async {
  final kind = await showPhoneDialog<String>(
    context: context,
    builder: (context) => SimpleDialog(
      title: const Text('Add extension'),
      children: [
        SimpleDialogOption(
          onPressed: () => Navigator.pop(context, 'instructions'),
          child: const Text('Add instruction bundle'),
        ),
        SimpleDialogOption(
          onPressed: () => Navigator.pop(context, 'import'),
          child: const Text('Import extension'),
        ),
      ],
    ),
  );
  if (kind == null || !context.mounted) return null;
  final name = TextEditingController();
  final version = TextEditingController(text: '1.0.0');
  final text = TextEditingController();
  final id = 'extension-${DateTime.now().microsecondsSinceEpoch}';
  return showPhoneDialog<bool>(
    context: context,
    builder: (_) => Align(
      alignment: Alignment.bottomCenter,
      child: SettingsFormDialog(
        title: kind == 'import' ? 'Import extension' : 'Add instruction bundle',
        controllers: [name, version, text],
        saveLabel: 'Install',
        failureMessage: kind == 'instructions'
            ? "Couldn't save the instructions. Try again."
            : null,
        fields: [
          if (kind == 'import')
            TextFormField(
              controller: text,
              minLines: 8,
              maxLines: 16,
              decoration: const InputDecoration(labelText: 'Extension JSON'),
              validator: (value) => value == null || value.trim().isEmpty
                  ? 'Choose a Kanto extension JSON file.'
                  : null,
            )
          else ...[
            TextFormField(
              controller: name,
              decoration: const InputDecoration(labelText: 'Name'),
              validator: (v) =>
                  v == null || v.trim().isEmpty ? 'Enter a name.' : null,
            ),
            TextFormField(
              controller: version,
              decoration: const InputDecoration(labelText: 'Version'),
            ),
            TextFormField(
              controller: text,
              minLines: 6,
              maxLines: 16,
              decoration: const InputDecoration(labelText: 'Instructions'),
            ),
          ],
        ],
        onSave: () => bridge.installExtension(
          machineId,
          jsonEncode({
            'expected_revision': null,
            'bundle': kind == 'import'
                ? jsonDecode(text.text)
                : {
                    'kind': 'instructions',
                    'id': id,
                    'name': name.text,
                    'version': version.text,
                    'text': text.text,
                  },
          }),
        ),
      ),
    ),
  );
}

Future<bool?> addMcpServer(
  BuildContext context,
  KantoBridge bridge,
  String machineId,
) {
  final name = TextEditingController();
  final address = TextEditingController();
  final command = TextEditingController();
  final arguments = TextEditingController(text: '[]');
  final environment = TextEditingController(text: '[]');
  var project = '';
  final json = TextEditingController();
  final secret = TextEditingController();
  var local = false;
  var importing = false;
  final id = 'mcp-${DateTime.now().microsecondsSinceEpoch}';
  return showPhoneDialog<bool>(
    context: context,
    builder: (_) => StatefulBuilder(
      builder: (context, setState) => Align(
        alignment: Alignment.bottomCenter,
        child: SettingsFormDialog(
          title: importing ? 'Import server' : 'Add server',
          subtitle: 'Starts off',
          controllers: [
            name,
            address,
            command,
            arguments,
            environment,
            json,
            secret,
          ],
          fields: [
            if (importing)
              TextFormField(
                controller: json,
                minLines: 8,
                maxLines: 16,
                decoration: const InputDecoration(labelText: 'Server JSON'),
              )
            else ...[
              TextFormField(
                controller: name,
                decoration: const InputDecoration(labelText: 'Name'),
                validator: (v) =>
                    v == null || v.trim().isEmpty ? 'Enter a name.' : null,
              ),
              PhoneSettingsDropdown<bool>(
                initialValue: local,
                decoration: const InputDecoration(labelText: 'Runs'),
                items: const [
                  DropdownMenuItem(value: false, child: Text('Remote')),
                  DropdownMenuItem(value: true, child: Text('Local command')),
                ],
                onChanged: (v) => setState(() => local = v!),
              ),
              if (!local) ...[
                TextFormField(
                  controller: address,
                  decoration: const InputDecoration(labelText: 'Address'),
                ),
                const Text(
                  'Save first, then choose this server under Secrets.',
                  style: TextStyle(fontSize: 12),
                ),
              ] else ...[
                TextFormField(
                  controller: command,
                  decoration: const InputDecoration(labelText: 'Command'),
                ),
                TextFormField(
                  controller: arguments,
                  decoration: const InputDecoration(
                    labelText: 'Arguments (JSON string array)',
                  ),
                ),
                ExpansionTile(
                  title: const Text('Advanced'),
                  maintainState: true,
                  children: [
                    _McpProjectField(
                      bridge: bridge,
                      machineId: machineId,
                      value: project,
                      onChanged: (value) => project = value,
                    ),
                    const SizedBox(height: 16),
                    TextFormField(
                      controller: environment,
                      decoration: const InputDecoration(labelText: 'Secrets'),
                    ),
                  ],
                ),
              ],
            ],
            const Text(
              'Use secret names for credentials; never put them in arguments. Servers aren’t sandboxed.',
              style: TextStyle(fontSize: 12),
            ),
            if (!importing)
              Align(
                alignment: Alignment.centerLeft,
                child: TextButton(
                  onPressed: () => setState(() => importing = true),
                  child: const Text('Import JSON'),
                ),
              ),
          ],
          onSave: () => bridge.saveMcpServer(
            machineId,
            jsonEncode({
              'expected_revision': null,
              'definition': importing
                  ? jsonDecode(json.text)
                  : {
                      'id': id,
                      'label': name.text,
                      'transport': local
                          ? {
                              'kind': 'stdio',
                              'executable': command.text,
                              'arguments': jsonDecode(arguments.text),
                              'project_id': project,
                              'environment': jsonDecode(environment.text),
                            }
                          : {
                              'kind': 'streamable_http',
                              'endpoint': address.text,
                              'bearer': null,
                            },
                    },
            }),
          ),
        ),
      ),
    ),
  );
}

class _McpProjectField extends StatefulWidget {
  const _McpProjectField({
    required this.bridge,
    required this.machineId,
    required this.value,
    required this.onChanged,
  });

  final KantoBridge bridge;
  final String machineId;
  final String value;
  final ValueChanged<String> onChanged;

  @override
  State<_McpProjectField> createState() => _McpProjectFieldState();
}

class _McpProjectFieldState extends State<_McpProjectField> {
  final _projects = SettingsRead<List<api.ProjectChoice>>();

  @override
  void initState() {
    super.initState();
    _projects.load(
      () => widget.bridge.botProjects(widget.machineId),
      () => setState(() {}),
    );
  }

  @override
  void dispose() {
    _projects.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final projects = _projects.value;
    return PhoneSettingsDropdown<String>(
      key: ValueKey(projects),
      initialValue: projects == null
          ? null
          : projects.any((choice) => choice.value == widget.value)
          ? widget.value
          : '',
      decoration: const InputDecoration(labelText: 'Project'),
      items: [
        const DropdownMenuItem(value: '', child: Text('None')),
        for (final project in projects ?? const <api.ProjectChoice>[])
          DropdownMenuItem(value: project.value, child: Text(project.label)),
      ],
      onChanged: projects == null ? null : (value) => widget.onChanged(value!),
    );
  }
}
