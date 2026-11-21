import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../rust/api.dart' as api;
import 'phone_preferences.dart';
import 'phone_settings_shell.dart';
import 'settings_widgets.dart';
import 'saved_memories_page.dart';
import 'settings_icon.dart';
import 'phone_settings_detail.dart'
    show PhoneSettingsTile, PhoneSettingsSwitch, SettingsRead;

class MemoryControls extends StatefulWidget {
  const MemoryControls({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.initial,
    this.onDirtyChanged,
  });
  final KantoBridge bridge;
  final String machineId;
  final api.MemorySettingsView initial;
  final ValueChanged<bool>? onDirtyChanged;

  @override
  State<MemoryControls> createState() => _MemoryControlsState();
}

class _MemoryControlsState extends State<MemoryControls> {
  late api.MemorySettingsView _saved = widget.initial;
  late String _mode = _saved.mode;
  late final _budget = TextEditingController(text: '${_saved.budgetTokens}');
  bool _saving = false;
  bool _refreshing = false;
  String? _budgetError;
  final _feedback = PhoneSettingsFeedback();
  final _read = SettingsRead<api.MemorySettingsView>();

  @override
  void dispose() {
    _feedback.clear();
    _read.cancel();
    _budget.dispose();
    super.dispose();
  }

  bool get _dirty =>
      _mode != _saved.mode || _budget.text != '${_saved.budgetTokens}';

  void _discard() => setState(() {
    _mode = _saved.mode;
    _budget.text = '${_saved.budgetTokens}';
    _budgetError = null;
    _feedback.clear();
    widget.onDirtyChanged?.call(false);
  });

  Future<void> _save() async {
    if (_saving || _refreshing) return;
    final finish = _feedback.begin(context);
    final budget = int.tryParse(_budget.text);
    if (budget == null || budget < 256 || budget > 8192) {
      setState(
        () => _budgetError = 'Memory size must be between 256 and 8192 tokens.',
      );
      return;
    }
    setState(() {
      _saving = true;
      _budgetError = null;
    });
    final request = api.MemorySettingsView(
      revision: _saved.revision,
      mode: _mode,
      modeLabel: _saved.modeLabel,
      modeHelp: _saved.modeHelp,
      budgetTokens: budget,
    );
    final bridge = widget.bridge;
    final id = widget.machineId;
    try {
      await bridge.saveMemorySettings(id, request);
    } catch (_) {
      if (mounted) {
        setState(() => _saving = false);
        finish("Couldn't save. Try again.");
      }
      return;
    }
    if (!mounted) return;
    setState(() {
      _saving = false;
      _saved = request;
      _budget.text = '$budget';
      _refreshing = true;
    });
    widget.onDirtyChanged?.call(_dirty);
    // A confirmed write is done. Retry only the read for the next revision.
    _read.load(() => bridge.memorySettings(id), () {
      final wasDirty = _dirty;
      setState(() {
        _saved = _read.value!;
        _refreshing = false;
        if (!wasDirty) {
          _mode = _saved.mode;
          _budget.text = '${_saved.budgetTokens}';
        }
      });
      widget.onDirtyChanged?.call(_dirty);
    });
  }

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      PhoneSettingsCard(
        children: [
          PhoneSettingsTile(
            referenceStyle: true,
            title: 'Memory',
            subtitle: _mode == 'off' ? 'Off until you turn it on' : null,
            iconWidget: const SettingsIcon('memory'),
            trailing: PhoneSettingsSwitch(
              value: _mode != 'off',
              onChanged: _saving
                  ? null
                  : (enabled) => setState(() {
                      _feedback.clear();
                      _mode = enabled ? 'direct' : 'off';
                      widget.onDirtyChanged?.call(_dirty);
                    }),
            ),
          ),
          if (_mode != 'off')
            Padding(
              padding: const EdgeInsets.all(12),
              child: DropdownButtonFormField<String>(
                key: ValueKey(_mode),
                initialValue: _mode,
                decoration: const InputDecoration(
                  labelText: 'Memory mode',
                  border: OutlineInputBorder(),
                ),
                items: const [
                  DropdownMenuItem(
                    value: 'file',
                    child: Text('Memory file only'),
                  ),
                  DropdownMenuItem(value: 'direct', child: Text('Main agent')),
                  DropdownMenuItem(value: 'agent', child: Text('Memory agent')),
                ],
                onChanged: _saving
                    ? null
                    : (value) => setState(() {
                        _feedback.clear();
                        _mode = value!;
                        widget.onDirtyChanged?.call(_dirty);
                      }),
              ),
            ),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 9),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    const Expanded(
                      child: Text(
                        'Tokens per lookup',
                        style: TextStyle(fontSize: 13, letterSpacing: 0),
                      ),
                    ),
                    SizedBox(
                      width: 112,
                      child: TextField(
                        controller: _budget,
                        enabled: !_saving,
                        keyboardType: TextInputType.number,
                        decoration: const InputDecoration(
                          isDense: true,
                          border: OutlineInputBorder(),
                        ),
                        onChanged: (_) {
                          _feedback.clear();
                          setState(() => _budgetError = null);
                          widget.onDirtyChanged?.call(_dirty);
                        },
                      ),
                    ),
                  ],
                ),
                if (_budgetError != null)
                  SettingsNote(_budgetError!, isError: true),
              ],
            ),
          ),
          Opacity(
            opacity: _mode == 'off' ? .5 : 1,
            child: PhoneSettingsTile(
              referenceStyle: true,
              title: 'Saved memories',
              iconWidget: const SettingsIcon('database'),
              trailing: _mode == 'off'
                  ? const Icon(Icons.chevron_right, size: 14)
                  : null,
              onTap: _mode == 'off'
                  ? null
                  : () => Navigator.of(context).push<void>(
                      PhoneSettingsRoute<void>(
                        reducedMotion: phoneSettingsReducedMotion(context),
                        builder: (_) => SavedMemoriesPage(
                          bridge: widget.bridge,
                          machineId: widget.machineId,
                        ),
                      ),
                    ),
            ),
          ),
        ],
      ),
      if (_dirty)
        Row(
          mainAxisAlignment: MainAxisAlignment.end,
          children: [
            TextButton(
              onPressed: _saving ? null : _discard,
              child: const Text('Discard'),
            ),
            FilledButton(
              onPressed: _saving || _refreshing ? null : _save,
              style: FilledButton.styleFrom(
                foregroundColor: KantoColors.of(context).textInverse,
              ),
              child: Text(
                _saving ? 'Saving…' : 'Save',
                style: const TextStyle(fontWeight: FontWeight.w600),
              ),
            ),
          ],
        ),
    ],
  );
}
