import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import 'phone_settings_detail.dart';
import 'focus_settings_dialog.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import 'settings_widgets.dart';
import 'phone_preferences.dart';

/// Access & devices on this phone: the devices paired with the connected machine. A device
/// can be revoked here, and a pairing ticket can be made for another phone.
class AccessDevicesPage extends StatefulWidget {
  const AccessDevicesPage({
    super.key,
    required this.bridge,
    required this.machineId,
    this.embedded = false,
  });

  final KantoBridge bridge;
  final bool embedded;

  /// The machine whose devices are shown, or null when none is chosen.
  final String? machineId;

  @override
  State<AccessDevicesPage> createState() => _AccessDevicesPageState();
}

class _AccessDevicesPageState extends State<AccessDevicesPage> {
  final _devices = SettingsRead<List<api.DeviceRow>>();
  final _feedback = PhoneSettingsFeedback();
  api.PairingOfferView? _offer;
  int _resource = 0;
  bool _acting = false;

  @override
  void initState() {
    super.initState();
    _reload();
  }

  @override
  void didUpdateWidget(AccessDevicesPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _resource++;
      _acting = false;
      _offer = null;
      _devices.cancel(clear: true);
      _reload();
    }
  }

  @override
  void dispose() {
    _devices.cancel();
    super.dispose();
  }

  void _reload() {
    final machineId = widget.machineId;
    final bridge = widget.bridge;
    if (machineId != null) {
      _devices.load(
        () async => List.of(await bridge.pairedDevices(machineId)),
        () => setState(() {}),
      );
    }
  }

  Future<void> _revoke(api.DeviceRow device) async {
    final machineId = widget.machineId;
    if (machineId == null || _acting) return;
    final resource = _resource;
    final confirmed = await showPhoneDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Revoke ${device.name}?'),
        content: const Text('It will need pairing again to reconnect.'),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(true),
            child: const Text('Revoke'),
          ),
        ],
      ),
    );
    if (!mounted || resource != _resource || confirmed != true || _acting) {
      return;
    }
    final finish = _feedback.begin(context);
    _acting = true;
    bool removed = false;
    try {
      removed = await widget.bridge.revokeDevice(
        machineId: machineId,
        deviceId: device.id,
      );
    } catch (_) {
      // The device list stays as it was until a successful read.
    }
    if (!mounted || resource != _resource) return;
    _acting = false;
    if (removed) {
      _reload();
    } else {
      finish("Couldn't remove the device. Try again.");
    }
  }

  Future<void> _createOffer() async {
    final machineId = widget.machineId;
    if (machineId == null || _acting) return;
    final resource = _resource;
    final finish = _feedback.begin(context);
    _acting = true;
    try {
      final offer = await widget.bridge.createPairingOffer(machineId);
      if (mounted && resource == _resource) setState(() => _offer = offer);
    } catch (_) {
      if (mounted && resource == _resource) {
        finish("Couldn't add the device. Try again.");
      }
    } finally {
      if (resource == _resource) _acting = false;
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final devices = _devices.value;
    final content = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (widget.machineId == null)
          const SettingsNote('No machine is chosen.')
        else ...[
          PhoneSettingsSection(
            title: 'Paired devices',
            referenceStyle: true,
            bottomSpacing: 0,
            action: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                IconButton(
                  tooltip: 'Refresh',
                  onPressed: _reload,
                  icon: const Icon(Icons.refresh, size: 18),
                ),
                const SizedBox(width: 6),
                OutlinedButton.icon(
                  onPressed: _createOffer,
                  icon: const Icon(Icons.add, size: 14),
                  label: const Text('Add device'),
                ),
              ],
            ),
            child: devices == null
                ? const SizedBox.shrink()
                : PhoneSettingsCard(
                    children: [
                      if (devices.isEmpty)
                        const PhoneSettingsEmpty('No paired devices.'),
                      for (final device in devices)
                        PhoneSettingsTile(
                          title: device.name,
                          referenceStyle: true,
                          trailing: IconButton(
                            tooltip: 'Revoke ${device.name}',
                            onPressed: device.enabled
                                ? () => _revoke(device)
                                : null,
                            icon: const Icon(Icons.block_outlined),
                          ),
                        ),
                    ],
                  ),
          ),

          if (_offer != null) ...[
            const SizedBox(height: 12),
            Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                border: Border.all(color: colors.border),
                borderRadius: BorderRadius.circular(10),
              ),
              child: SelectableText(
                _offer!.ticket,
                style: TextStyle(color: colors.textPrimary, fontSize: 13),
              ),
            ),
            const SettingsNote(
              'Enter this ticket on the other phone. It stops working when it expires.',
            ),
          ],
        ],
      ],
    );
    if (widget.embedded) return content;
    return PhoneSettingsDetail(
      title: 'Access & devices',
      referenceStyle: true,
      surfaceColor: focusSettingsBackground(context),
      topPadding: 17,
      children: [content],
    );
  }
}
