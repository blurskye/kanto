import 'package:flutter/material.dart';

import 'focus_settings_dialog.dart' show focusSettingsBackground;

import '../bridge.dart';
import '../rust/api.dart' as api;
import 'phone_settings_detail.dart';
import 'extension_install_dialog.dart';
import 'settings_widgets.dart';

/// Installed extensions and MCP servers on the selected machine.
class ExtensionsMcpPage extends StatefulWidget {
  const ExtensionsMcpPage({
    super.key,
    required this.bridge,
    required this.machineId,
  });

  final KantoBridge bridge;
  final String? machineId;

  @override
  State<ExtensionsMcpPage> createState() => _ExtensionsMcpPageState();
}

class _ExtensionsMcpPageState extends State<ExtensionsMcpPage> {
  late String? _machineId = widget.machineId;
  final _extensions = SettingsRead<List<api.PhoneExtensionView>>();
  final _servers = SettingsRead<List<api.PhoneMcpServer>>();

  @override
  void initState() {
    super.initState();
    _reload();
  }

  @override
  void didUpdateWidget(ExtensionsMcpPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _select(widget.machineId);
    }
  }

  @override
  void dispose() {
    _extensions.cancel();
    _servers.cancel();
    super.dispose();
  }

  void _select(String? machineId) {
    _extensions.cancel(clear: true);
    _servers.cancel(clear: true);
    setState(() => _machineId = machineId);
    _reload();
  }

  Future<void> _reload() async {
    final machineId = _machineId;
    if (machineId == null) return;
    final bridge = widget.bridge;
    await Future.wait([
      _extensions.load(
        () async => (await bridge.extensionsList(machineId)).items,
        () => setState(() {}),
      ),
      _servers.load(
        () async => (await bridge.mcpList(machineId)).items,
        () => setState(() {}),
      ),
    ]);
  }

  Future<void> _add(
    Future<bool?> Function(BuildContext, KantoBridge, String) show,
  ) async {
    final id = _machineId!;
    final bridge = widget.bridge;
    if (await show(context, bridge, id) == true &&
        mounted &&
        id == _machineId &&
        bridge == widget.bridge) {
      await _reload();
    }
  }

  @override
  Widget build(BuildContext context) {
    final extensions = _extensions.value;
    final servers = _servers.value;
    return PhoneSettingsDetail(
      surfaceColor: focusSettingsBackground(context),
      title: 'Extensions & MCP',
      onRefresh: _reload,
      machinePicker: PhoneSettingsMachinePicker(
        bridge: widget.bridge,
        value: _machineId,
        referenceStyle: true,
        onChanged: _select,
      ),
      children: [
        if (_machineId == null)
          const SettingsNote('No machine is chosen.')
        else ...[
          PhoneSettingsSection(
            title: 'Extensions',
            action: FilledButton(
              onPressed: () => _add(addExtension),
              child: const Text('+ Add extension'),
            ),
            child: extensions == null
                ? const SizedBox.shrink()
                : PhoneSettingsCard(
                    children: [
                      if (extensions.isEmpty)
                        const PhoneSettingsEmpty('Nothing installed'),
                      for (final extension in extensions)
                        PhoneSettingsTile(
                          title: extension.name,
                          icon: Icons.extension_outlined,
                          subtitle:
                              '${extension.kind} · Version ${extension.version} · '
                              '${extension.grantedTools.length} tools allowed',
                          trailing: extension.enabled
                              ? null
                              : const Text('Off'),
                        ),
                    ],
                  ),
          ),
          PhoneSettingsSection(
            title: 'MCP servers',
            action: FilledButton(
              onPressed: () => _add(addMcpServer),
              child: const Text('+ Add server'),
            ),
            child: servers == null
                ? const SizedBox.shrink()
                : PhoneSettingsCard(
                    children: [
                      if (servers.isEmpty)
                        const PhoneSettingsEmpty('No servers yet'),
                      for (final server in servers)
                        PhoneSettingsTile(
                          title: server.name,
                          icon: Icons.electrical_services_outlined,
                          subtitle:
                              '${server.tools.length} tools · '
                              '${server.grantedTools.length} granted',
                          trailing: server.enabled ? null : const Text('Off'),
                        ),
                    ],
                  ),
          ),
        ],
      ],
    );
  }
}
