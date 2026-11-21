import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../pairing/pairing_screen.dart';
import '../rust/api.dart' as api;
import 'settings_widgets.dart';
import 'phone_preferences.dart';
import 'focus_settings_dialog.dart';
import 'phone_settings_detail.dart';
import 'phone_confirm_sheet.dart';
import 'access_devices_page.dart';
import 'settings_form_dialog.dart';
import 'settings_icon.dart';
import 'machine_details.dart';
import '../phone_motion.dart';

/// Connected machines on this phone: the computers this phone is paired with. The app
/// opens the default one first. Forgetting a machine only removes it from this phone.
class ConnectedMachinesPage extends StatefulWidget {
  const ConnectedMachinesPage({super.key, required this.bridge});

  final KantoBridge bridge;

  @override
  State<ConnectedMachinesPage> createState() => _ConnectedMachinesPageState();
}

class _ConnectedMachinesPageState extends State<ConnectedMachinesPage> {
  final _machines = SettingsRead<List<api.MachineSummary>>();
  final _feedback = PhoneSettingsFeedback();
  String? _selected;
  bool _changing = false;

  @override
  void initState() {
    super.initState();
    _reload();
  }

  @override
  void didUpdateWidget(ConnectedMachinesPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge) {
      _machines.cancel(clear: true);
      _selected = null;
      _changing = false;
      _reload();
    }
  }

  @override
  void dispose() {
    _machines.cancel();
    super.dispose();
  }

  Future<void> _details(api.MachineSummary machine) {
    final bridge = widget.bridge;
    return showPhoneSheet<void>(
      context: context,
      builder: (sheetContext) => SettingsFormDialog(
        title: machine.label,
        controllers: const [],
        fields: [
          MachineDetailsView(bridge: bridge, machineId: machine.id),
          OutlinedButton(
            onPressed: () async {
              if (!mounted || widget.bridge != bridge || _changing) return;
              Navigator.of(sheetContext).pop();
              await _run(
                machine.isDefault
                    ? bridge.clearDefaultMachine
                    : () => bridge.setDefaultMachine(machine.id),
                PhoneSettingsFeedback.saveFailure,
              );
            },
            child: Text(machine.isDefault ? 'Clear default' : 'Make default'),
          ),
          OutlinedButton(
            onPressed: () async {
              if (!mounted || widget.bridge != bridge || _changing) return;
              Navigator.of(sheetContext).pop();
              await _forget(machine);
            },
            child: Text('Forget ${machine.label}'),
          ),
        ],
      ),
    );
  }

  void _reload() {
    final bridge = widget.bridge;
    _machines.load(() async => List.of(await bridge.pairedMachines()), () {
      setState(() {});
    });
  }

  Future<void> _run(Future<void> Function() action, String message) async {
    if (_changing) return;
    _changing = true;
    final bridge = widget.bridge;
    // The owning route may still be closing its sheet when the write finishes.
    final finish = _feedback.begin(context);
    try {
      await action();
    } catch (_) {
      if (mounted && widget.bridge == bridge) finish(message);
      return;
    } finally {
      if (mounted && widget.bridge == bridge) _changing = false;
    }
    if (mounted && widget.bridge == bridge) _reload();
  }

  Future<void> _forget(api.MachineSummary machine) async {
    final bridge = widget.bridge;
    final confirmed = await confirmPhoneAction(
      context: context,
      title: 'Forget ${machine.label}?',
      message: 'It is removed from this phone only.',
      confirmLabel: 'Forget',
    );
    if (!mounted || widget.bridge != bridge || !confirmed) return;
    await _run(
      () => bridge.forgetMachine(machine.id),
      "Couldn't remove the machine. Try again.",
    );
  }

  Future<void> _pair() async {
    await Navigator.of(context).push<void>(
      MaterialPageRoute<void>(
        builder: (_) => Scaffold(
          appBar: AppBar(title: const Text('Pair a machine')),
          body: PairingScreen(
            bridge: widget.bridge,
            onPaired: (machine) => Navigator.of(context).pop(),
          ),
        ),
      ),
    );
    if (mounted) _reload();
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final machines = _machines.value ?? const <api.MachineSummary>[];
    final selected =
        machines.where((m) => m.id == _selected).firstOrNull ??
        machines.where((m) => m.isDefault).firstOrNull ??
        machines.firstOrNull;
    return PhoneSettingsDetail(
      title: 'Connected machines',
      referenceStyle: true,
      surfaceColor: focusSettingsBackground(context),
      topPadding: 17,
      children: [
        Builder(
          builder: (context) {
            if (_machines.value == null) return const SizedBox.shrink();
            if (machines.isEmpty) {
              return const SettingsNote('No machines are paired yet.');
            }
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                PhoneSettingsCard(
                  children: [
                    for (final machine in machines)
                      PhoneSettingsTile(
                        title: machine.label,
                        iconWidget: const SettingsIcon('Storage & data'),
                        referenceStyle: true,
                        trailing: machine.id == selected?.id
                            ? Container(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 6,
                                  vertical: 3,
                                ),
                                decoration: BoxDecoration(
                                  color: colors.raised,
                                  borderRadius: BorderRadius.circular(5),
                                ),
                                child: Text(
                                  'In use',
                                  style: TextStyle(
                                    color: colors.textMuted,
                                    fontSize: 10,
                                  ),
                                ),
                              )
                            : null,
                        onTap: () {
                          setState(() => _selected = machine.id);
                          _details(machine);
                        },
                      ),
                  ],
                ),
                if (selected != null) ...[
                  const SizedBox(height: 26),
                  AccessDevicesPage(
                    key: ValueKey(selected.id),
                    bridge: widget.bridge,
                    machineId: selected.id,
                    embedded: true,
                  ),
                ],
              ],
            );
          },
        ),
        const SizedBox(height: 16),
        Align(
          alignment: Alignment.centerLeft,
          child: OutlinedButton(
            onPressed: _pair,
            child: const Text('Add remote machine'),
          ),
        ),
      ],
    );
  }
}
