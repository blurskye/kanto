import 'package:flutter/material.dart';

import '../bridge.dart';
import 'focus_settings_dialog.dart' show focusSettingsBackground;
import '../rust/api.dart' as api;
import 'phone_settings_detail.dart';
import 'settings_widgets.dart';
import 'settings_icon.dart';
import 'instructions_sheet.dart';
import 'memory_controls.dart';

class ContextMemoryPage extends StatefulWidget {
  const ContextMemoryPage({
    super.key,
    required this.bridge,
    required this.machineId,
  });
  final KantoBridge bridge;
  final String? machineId;

  @override
  State<ContextMemoryPage> createState() => _ContextMemoryPageState();
}

class _ContextMemoryPageState extends State<ContextMemoryPage> {
  late String? _machineId = widget.machineId;
  final _settings = SettingsRead<api.MemorySettingsView>();
  final _memoryFile = SettingsRead<String>();
  final _instructionText = SettingsRead<api.InstructionsView>();
  bool _editing = false;
  bool _memoryDirty = false;

  @override
  void initState() {
    super.initState();
    _loadMachine();
  }

  @override
  void didUpdateWidget(ContextMemoryPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.machineId == widget.machineId &&
        oldWidget.bridge == widget.bridge) {
      return;
    }
    if (oldWidget.machineId != widget.machineId) _machineId = widget.machineId;
    _loadMachine();
  }

  @override
  void dispose() {
    _cancelReads();
    super.dispose();
  }

  void _cancelReads() {
    _settings.cancel(clear: true);
    _memoryFile.cancel(clear: true);
    _instructionText.cancel(clear: true);
  }

  void _loaded() => setState(() {});

  void _loadMachine() {
    _cancelReads();
    _memoryDirty = false;
    final id = _machineId;
    if (id == null) return;
    final bridge = widget.bridge;
    _settings.load(() => bridge.memorySettings(id), _loaded);
    _memoryFile.load(() => bridge.memoryFile(id), _loaded);
    _instructionText.load(() => bridge.loadInstructions(id), _loaded);
  }

  bool _current(KantoBridge bridge, String id) =>
      mounted && widget.bridge == bridge && _machineId == id;

  Future<void> _instructions(api.InstructionsView view) async {
    final id = _machineId!;
    final bridge = widget.bridge;
    setState(() => _editing = true);
    await showInstructionsSheet(
      context,
      title: 'Instructions for every agent',
      text: view.text,
      onSave: (text) async {
        if (!_current(bridge, id)) throw StateError('Machine changed');
        await bridge.saveInstructions(id, view.revision, text);
      },
    );
    if (!mounted) return;
    setState(() => _editing = false);
    if (_current(bridge, id)) {
      _instructionText.load(() => bridge.loadInstructions(id), _loaded);
    }
  }

  Future<void> _file(String text) async {
    final id = _machineId!;
    final bridge = widget.bridge;
    setState(() => _editing = true);
    await showInstructionsSheet(
      context,
      title: 'Memory file',
      text: text,
      onSave: (next) async {
        if (!_current(bridge, id)) throw StateError('Machine changed');
        await bridge.saveMemoryFile(id, text, next);
      },
    );
    if (!mounted) return;
    setState(() => _editing = false);
    if (_current(bridge, id)) {
      _memoryFile.load(() => bridge.memoryFile(id), _loaded);
    }
  }

  @override
  Widget build(BuildContext context) {
    final settings = _settings.value;
    final file = _memoryFile.value;
    final instructions = _instructionText.value;
    return PhoneSettingsDetail(
      referenceStyle: true,
      title: 'Context & memory',
      surfaceColor: focusSettingsBackground(context),
      machinePicker: PhoneSettingsMachinePicker(
        bridge: widget.bridge,
        value: _machineId,
        referenceStyle: true,
        onChanged: _editing || _memoryDirty
            ? null
            : (id) => setState(() {
                _machineId = id;
                _loadMachine();
              }),
      ),
      children: [
        if (_machineId == null) const SettingsNote('No machine is chosen.'),
        if (instructions != null)
          PhoneSettingsSection(
            referenceStyle: true,
            title: 'Instructions',
            child: PhoneSettingsCard(
              children: [
                PhoneSettingsTile(
                  referenceStyle: true,
                  title: 'For every agent',
                  subtitle: instructions.text.trim().isEmpty
                      ? 'None'
                      : instructions.text.trim().split('\n').first,
                  iconWidget: const SettingsIcon('file'),
                  onTap: () => _instructions(instructions),
                ),
              ],
            ),
          ),
        if (settings != null)
          PhoneSettingsSection(
            referenceStyle: true,
            title: 'Memory',
            child: MemoryControls(
              key: ValueKey((widget.bridge, _machineId, settings.revision)),
              bridge: widget.bridge,
              machineId: _machineId!,
              initial: settings,
              onDirtyChanged: (dirty) => setState(() => _memoryDirty = dirty),
            ),
          ),
        if (file != null && (settings?.mode == 'file' || file.isNotEmpty))
          PhoneSettingsSection(
            referenceStyle: true,
            title: 'Memory file',
            action: TextButton(
              onPressed: () => _file(file),
              child: const Text('Edit'),
            ),
            child: PhoneSettingsCard(
              children: [
                Padding(
                  padding: const EdgeInsets.all(11),
                  child: SelectableText(
                    file.isEmpty ? 'The memory file is empty.' : file,
                  ),
                ),
              ],
            ),
          ),
      ],
    );
  }
}
