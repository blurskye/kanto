import 'package:flutter/material.dart';

import '../bridge.dart';
import '../rust/api.dart' as api;
import 'phone_settings_detail.dart';

/// A look at the selected machine, not at the device rendering this sheet.
class MachineDetailsView extends StatefulWidget {
  const MachineDetailsView({
    super.key,
    required this.bridge,
    required this.machineId,
  });

  final KantoBridge bridge;
  final String machineId;

  @override
  State<MachineDetailsView> createState() => _MachineDetailsViewState();
}

class _MachineDetailsViewState extends State<MachineDetailsView> {
  api.MachineDetails? _details;
  bool _pending = true;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final details = await widget.bridge.machineDetails(widget.machineId);
      if (details.machineId != widget.machineId) throw StateError('Wrong machine');
      if (!mounted) return;
      setState(() {
        _details = details;
        _pending = false;
      });
    } catch (_) {
      if (mounted) {
        setState(() {
          _pending = false;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final details = _details;
    if (details == null) {
      if (_pending) return const LinearProgressIndicator();
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Semantics(
            liveRegion: true,
            child: const Text("Couldn't load machine details."),
          ),
          TextButton(
            style: TextButton.styleFrom(
              minimumSize: const Size(0, 44),
              padding: EdgeInsets.zero,
            ),
            onPressed: () {
              setState(() => _pending = true);
              _load();
            },
            child: const Text('Try again'),
          ),
        ],
      );
    }
    final platform = details.platform?.trim();
    final name = details.machineName?.trim();
    return PhoneSettingsCard(
      children: [
        if (name != null && name.isNotEmpty)
          PhoneSettingsTile(title: 'Machine name', subtitle: name),
        if (platform != null && platform.isNotEmpty)
          PhoneSettingsTile(
            title: 'Platform',
            subtitle: switch (platform) {
              'linux' => 'Linux',
              'macos' => 'macOS',
              'windows' => 'Windows',
              _ => platform,
            },
          ),
        PhoneSettingsTile(
          title: 'Paired devices',
          subtitle: '${details.pairedDeviceCount}',
        ),
      ],
    );
  }
}
