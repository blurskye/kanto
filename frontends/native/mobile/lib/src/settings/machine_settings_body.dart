import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../rust/api.dart' as api;
import 'phone_settings_detail.dart' show SettingsRead;

/// A machine picker above a machine-owned settings page. Changing it never
/// changes the app's default machine or another page's selection.
class MachineSettingsBody extends StatefulWidget {
  const MachineSettingsBody({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.onChanged,
    required this.child,
    this.enabled = true,
  });

  final KantoBridge bridge;
  final String? machineId;
  final ValueChanged<String> onChanged;
  final Widget child;
  final bool enabled;

  @override
  State<MachineSettingsBody> createState() => _MachineSettingsBodyState();
}

class _MachineSettingsBodyState extends State<MachineSettingsBody> {
  final _machines = SettingsRead<List<api.MachineSummary>>();

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(MachineSettingsBody oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge) {
      _machines.cancel(clear: true);
      _load();
    }
  }

  void _load() =>
      _machines.load(widget.bridge.pairedMachines, () => setState(() {}));

  @override
  void dispose() {
    _machines.cancel();
    super.dispose();
  }

  Widget _picker(BuildContext context) {
    final machines = _machines.value;
    if (machines == null || machines.isEmpty) return const SizedBox.shrink();
    return Container(
      padding: const EdgeInsets.fromLTRB(12, 7, 12, 8),
      decoration: BoxDecoration(
        border: Border(
          bottom: BorderSide(color: KantoColors.of(context).border),
        ),
      ),
      child: DropdownButtonFormField<String>(
        key: ValueKey(widget.machineId),
        initialValue: machines.any((m) => m.id == widget.machineId)
            ? widget.machineId
            : null,
        isExpanded: true,
        decoration: const InputDecoration(
          hintText: 'Choose a machine',
          isDense: true,
          contentPadding: EdgeInsets.symmetric(horizontal: 12, vertical: 10),
          border: OutlineInputBorder(),
        ),
        items: [
          for (final machine in machines)
            DropdownMenuItem(value: machine.id, child: Text(machine.label)),
        ],
        onChanged: widget.enabled
            ? (id) {
                if (id != null && id != widget.machineId) widget.onChanged(id);
              }
            : null,
      ),
    );
  }

  @override
  Widget build(BuildContext context) => SafeArea(
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _picker(context),
        Expanded(child: widget.child),
      ],
    ),
  );
}
