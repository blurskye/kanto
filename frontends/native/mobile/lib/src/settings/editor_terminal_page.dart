import 'dart:convert';

import 'package:flutter/material.dart';

import '../bridge.dart';
import 'focus_settings_dialog.dart' show focusSettingsBackground;
import 'settings_disclosure.dart';
import 'phone_settings_detail.dart';
import 'phone_preferences.dart';
import 'settings_form_dialog.dart';
import 'settings_widgets.dart';

class EditorTerminalPage extends StatefulWidget {
  const EditorTerminalPage({
    super.key,
    required this.bridge,
    required this.machineId,
  });
  final KantoBridge bridge;
  final String? machineId;

  @override
  State<EditorTerminalPage> createState() => _EditorTerminalPageState();
}

class _EditorTerminalPageState extends State<EditorTerminalPage> {
  late String? _machineId = widget.machineId;
  Map<String, dynamic>? _configuration;
  final _read = SettingsRead<Map<String, dynamic>>();
  final _feedback = PhoneSettingsFeedback();
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(EditorTerminalPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.machineId != widget.machineId ||
        oldWidget.bridge != widget.bridge) {
      _reset(widget.machineId);
    }
  }

  @override
  void dispose() {
    _read.cancel();
    _feedback.clear();
    super.dispose();
  }

  void _reset(String? machineId) {
    _read.cancel(clear: true);
    _feedback.clear();
    _machineId = machineId;
    _configuration = null;
    _busy = false;
    _load();
  }

  Future<void> _load() async {
    final id = _machineId;
    final bridge = widget.bridge;
    if (id == null || _busy) return;
    await _read.load(
      () async =>
          jsonDecode(await bridge.editorSettings(id)) as Map<String, dynamic>,
      () => setState(() => _configuration = _read.value),
    );
  }

  Map<String, dynamic> get _editor =>
      _configuration!['preferences']['editor'] as Map<String, dynamic>;

  Future<void> _save(void Function(Map<String, dynamic>) change) async {
    final id = _machineId!;
    final bridge = widget.bridge;
    _read.cancel();
    final next = jsonDecode(jsonEncode(_configuration)) as Map<String, dynamic>;
    change(next['preferences']['editor'] as Map<String, dynamic>);
    final saved =
        jsonDecode(await bridge.saveEditorSettings(id, jsonEncode(next)))
            as Map<String, dynamic>;
    if (mounted && id == _machineId && bridge == widget.bridge) {
      setState(() => _configuration = saved);
    }
  }

  Future<void> _program(String key, String title) async {
    _feedback.clear();
    final command = _editor[key] as Map<String, dynamic>?;
    final program = TextEditingController(
      text: command?['executable'] as String? ?? '',
    );
    final arguments = TextEditingController(
      text: (command?['arguments'] as List<dynamic>? ?? []).join('\n'),
    );
    await showModalBottomSheet<bool>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      isDismissible: false,
      enableDrag: false,
      builder: (_) => SettingsFormDialog(
        title: title,
        subtitle: key == 'shell' ? 'New terminals use this' : null,
        controllers: [program, arguments],
        fields: [
          TextFormField(
            controller: program,
            autofocus: true,
            decoration: InputDecoration(
              labelText: 'Program',
              hintText: key == 'shell' ? '/bin/zsh' : 'code',
            ),
          ),
          TextFormField(
            controller: arguments,
            minLines: 3,
            maxLines: 6,
            decoration: const InputDecoration(
              labelText: 'Arguments, one per line',
            ),
          ),
          if (key == 'external_editor')
            const Text(
              'Graphical editors need a wait option, like code --wait.',
            ),
        ],
        onSave: () => _save(
          (editor) => editor[key] = program.text.trim().isEmpty
              ? null
              : {
                  'executable': program.text.trim(),
                  'arguments': arguments.text.isEmpty
                      ? <String>[]
                      : arguments.text.split('\n'),
                },
        ),
      ),
    );
  }

  Future<void> _language([int? index]) async {
    _feedback.clear();
    final rows = _editor['language_servers'] as List<dynamic>;
    final row = index == null ? null : rows[index] as Map<String, dynamic>;
    final language = TextEditingController(
      text: row?['language'] as String? ?? '',
    );
    final server = TextEditingController(
      text: row?['server_id'] as String? ?? '',
    );
    var formatting = row?['formatting'] as bool? ?? true;
    var diagnostics = row?['diagnostics'] as bool? ?? true;
    await showModalBottomSheet<bool>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      isDismissible: false,
      enableDrag: false,
      builder: (_) => StatefulBuilder(
        builder: (context, update) => SettingsFormDialog(
          title: index == null ? 'Add language' : language.text,
          controllers: [language, server],
          fields: [
            TextFormField(
              controller: language,
              autofocus: true,
              decoration: const InputDecoration(
                labelText: 'Language',
                hintText: 'rust',
              ),
              validator: (value) {
                if (value == null || value.trim().isEmpty) {
                  return 'Enter a language.';
                }
                if (rows.indexed.any(
                  (entry) =>
                      entry.$1 != index &&
                      (entry.$2['language'] as String).toLowerCase() ==
                          value.trim().toLowerCase(),
                )) {
                  return 'That language is already set up.';
                }
                return null;
              },
            ),
            TextFormField(
              controller: server,
              decoration: const InputDecoration(
                labelText: 'Server',
                hintText: 'rust-analyzer',
              ),
            ),
            const Text('Leave the server empty to turn this language off.'),
            PhoneSettingsCard(
              children: [
                PhoneSettingsTile(
                  title: 'Formatting',
                  trailing: PhoneSettingsSwitch(
                    value: formatting,
                    onChanged: (value) => update(() => formatting = value),
                  ),
                ),
                PhoneSettingsTile(
                  title: 'Diagnostics',
                  trailing: PhoneSettingsSwitch(
                    value: diagnostics,
                    onChanged: (value) => update(() => diagnostics = value),
                  ),
                ),
              ],
            ),
          ],
          onRemove: index == null
              ? null
              : () => _save(
                  (editor) => (editor['language_servers'] as List<dynamic>)
                      .removeAt(index),
                ),
          onSave: () => _save((editor) {
            final next = {
              'language': language.text.trim(),
              'server_id': server.text.trim().isEmpty
                  ? null
                  : server.text.trim(),
              'formatting': formatting,
              'diagnostics': diagnostics,
            };
            final languages = editor['language_servers'] as List<dynamic>;
            if (index == null) {
              languages.add(next);
            } else {
              languages[index] = next;
            }
          }),
        ),
      ),
    );
  }

  Future<void> _vim(bool value) async {
    final finish = _feedback.begin(context);
    final id = _machineId;
    final bridge = widget.bridge;
    setState(() => _busy = true);
    try {
      await _save((editor) => editor['vim_mode'] = value);
    } catch (_) {
      finish("Couldn't save the Vim setting. Try again.");
    } finally {
      if (mounted && id == _machineId && bridge == widget.bridge) {
        setState(() => _busy = false);
        _load();
      }
    }
  }

  @override
  Widget build(BuildContext context) => PhoneSettingsDetail(
    referenceStyle: true,
    title: 'Editor & terminal',
    surfaceColor: focusSettingsBackground(context),
    machinePicker: PhoneSettingsMachinePicker(
      referenceStyle: true,
      bridge: widget.bridge,
      value: _machineId,
      onChanged: _busy ? null : (id) => setState(() => _reset(id)),
    ),
    onRefresh: () {
      _feedback.clear();
      return _load();
    },
    children: [
      if (_machineId == null)
        const SettingsNote('No machine is chosen.')
      else if (_configuration == null)
        const Center(child: CircularProgressIndicator(strokeWidth: 2)),
      if (_configuration != null) ...[
        PhoneSettingsSection(
          referenceStyle: true,
          title: 'Editor',
          child: PhoneSettingsCard(
            children: [
              PhoneSettingsTile(
                referenceStyle: true,
                title: 'External editor',
                subtitle:
                    _editor['external_editor']?['executable'] as String? ??
                    'Built-in editor',
                onTap: _busy
                    ? null
                    : () => _program('external_editor', 'External editor'),
              ),
              PhoneSettingsTile(
                title: 'Vim keys',
                subtitle: 'In the terminal editor',
                trailing: PhoneSettingsSwitch(
                  value: _editor['vim_mode'] as bool,
                  onChanged: _busy ? null : _vim,
                ),
              ),
            ],
          ),
        ),
        PhoneSettingsSection(
          referenceStyle: true,
          title: 'Terminal',
          child: PhoneSettingsCard(
            children: [
              PhoneSettingsTile(
                referenceStyle: true,
                title: 'Shell',
                subtitle:
                    _editor['shell']?['executable'] as String? ??
                    'System default',
                onTap: _busy ? null : () => _program('shell', 'Shell'),
              ),
            ],
          ),
        ),
        PhoneSettingsSection(
          referenceStyle: true,
          title: 'Language servers',
          action: OutlinedButton.icon(
            onPressed: _busy ? null : () => _language(),
            icon: const Text('+'),
            label: const Text('Add language'),
          ),
          child: PhoneSettingsCard(
            children: [
              if ((_editor['language_servers'] as List<dynamic>).isEmpty)
                const PhoneSettingsEmpty('Using the default for each language'),
              for (final entry
                  in (_editor['language_servers'] as List<dynamic>).indexed)
                PhoneSettingsTile(
                  title: entry.$2['language'] as String,
                  subtitle: entry.$2['server_id'] as String? ?? 'Off',
                  onTap: _busy ? null : () => _language(entry.$1),
                ),
            ],
          ),
        ),
        SettingsDisclosure(
          title: 'More settings',
          children: [
            Align(
              alignment: Alignment.centerLeft,
              child: OutlinedButton(
                onPressed: _busy ? null : _access,
                child: const Text('Language server access'),
              ),
            ),
          ],
        ),
      ],
    ],
  );

  Future<void> _access() async {
    _feedback.clear();
    var codeTools = _editor['code_tools'] as bool? ?? false;
    var format = _editor['format_after_edits'] as bool? ?? false;
    await showModalBottomSheet<bool>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      sheetAnimationStyle: AnimationStyle.noAnimation,
      builder: (_) => StatefulBuilder(
        builder: (context, update) => SettingsFormDialog(
          title: 'Language server access',
          controllers: const [],
          fields: [
            PhoneSettingsTile(
              title: 'Code tools for the agent',
              trailing: PhoneSettingsSwitch(
                value: codeTools,
                onChanged: (value) => update(() => codeTools = value),
              ),
            ),
            PhoneSettingsTile(
              title: 'Format files after agent edits',
              trailing: PhoneSettingsSwitch(
                value: format,
                onChanged: (value) => update(() => format = value),
              ),
            ),
          ],
          onSave: () => _save((editor) {
            editor['code_tools'] = codeTools;
            editor['format_after_edits'] = format;
          }),
        ),
      ),
    );
  }
}
