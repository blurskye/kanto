import 'package:flutter/material.dart';

import '../bridge.dart';
import '../rust/api.dart' as api;
import 'phone_preferences.dart';
import 'phone_settings_detail.dart';
import 'settings_widgets.dart';
import 'connector_setup_dialog.dart';

/// The configured connections on the selected machine.
class ConnectorsPage extends StatefulWidget {
  const ConnectorsPage({
    super.key,
    required this.bridge,
    required this.machineId,
  });

  final KantoBridge bridge;
  final String? machineId;

  @override
  State<ConnectorsPage> createState() => _ConnectorsPageState();
}

class _ConnectorsPageState extends State<ConnectorsPage> {
  late String? _machineId = widget.machineId;
  final _connectors = SettingsRead<List<api.ConnectorRow>>();
  final _setupRead = SettingsRead<bool?>();
  final _feedback = PhoneSettingsFeedback();
  bool _opening = false;

  @override
  void initState() {
    super.initState();
    _reload();
  }

  @override
  void didUpdateWidget(ConnectorsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _select(widget.machineId);
    }
  }

  @override
  void dispose() {
    _connectors.cancel();
    _setupRead.cancel();
    _feedback.clear();
    super.dispose();
  }

  void _select(String? machineId) {
    _connectors.cancel(clear: true);
    _setupRead.cancel();
    _feedback.clear();
    setState(() {
      _machineId = machineId;
      _opening = false;
    });
    _reload();
  }

  void _setup(BuildContext anchor, String service) {
    final machineId = _machineId;
    if (machineId == null || _opening) return;
    final bridge = widget.bridge;
    final finish = _feedback.begin(anchor);
    _opening = true;
    var attempts = 0;
    var rejected = false;
    _setupRead.load(
      () async {
        if (!anchor.mounted || ModalRoute.of(anchor)?.isCurrent == false) {
          return null;
        }
        try {
          return await setupConnector(anchor, bridge, machineId, service);
        } catch (_) {
          if (++attempts < 3) rethrow;
          rejected = true;
          return null;
        }
      },
      () {
        _opening = false;
        if (rejected) finish("Couldn't open the connection. Try again.");
        if (_setupRead.value == true) _reload();
      },
    );
  }

  Future<void> _reload() async {
    final machineId = _machineId;
    if (machineId == null) return;
    final bridge = widget.bridge;
    await _connectors.load(
      () => bridge.connectorsList(machineId),
      () => setState(() {}),
    );
  }

  @override
  Widget build(BuildContext context) => PhoneSettingsDetail(
    title: 'Connectors',
    referenceStyle: true,
    onRefresh: _reload,
    machinePicker: PhoneSettingsMachinePicker(
      bridge: widget.bridge,
      value: _machineId,
      referenceStyle: true,
      onChanged: _select,
    ),
    children: [
      if (_machineId != null)
        PhoneSettingsSection(
          title: 'Add a connection',
          child: Column(
            children: [
              for (final service in [
                (
                  'telegram',
                  'Telegram',
                  'Chat with your bots from Telegram',
                  const Color(0xff2aabee),
                  Icons.send_outlined,
                ),
                (
                  'discord',
                  'Discord',
                  'Bring a bot into your server',
                  const Color(0xff5865f2),
                  Icons.sports_esports_outlined,
                ),
                (
                  'slack',
                  'Slack',
                  'Add a bot to your workspace',
                  const Color(0xff611f69),
                  Icons.tag,
                ),
              ])
                Padding(
                  padding: const EdgeInsets.only(bottom: 9),
                  child: PhoneSettingsCard(
                    children: [
                      Builder(
                        key: ValueKey((widget.bridge, _machineId)),
                        builder: (anchor) => InkWell(
                          onTap: () => _setup(anchor, service.$1),
                          child: Padding(
                            padding: const EdgeInsets.all(12),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              children: [
                                Align(
                                  alignment: Alignment.centerLeft,
                                  child: Container(
                                    width: 31,
                                    height: 31,
                                    decoration: BoxDecoration(
                                      color: service.$4,
                                      borderRadius: BorderRadius.circular(9),
                                    ),
                                    child: Icon(
                                      service.$5,
                                      color: Colors.white,
                                      size: 21,
                                    ),
                                  ),
                                ),
                                const SizedBox(height: 7),
                                Text(
                                  service.$2,
                                  style: const TextStyle(
                                    fontSize: 13,
                                    fontWeight: FontWeight.w500,
                                  ),
                                ),
                                const SizedBox(height: 6),
                                Text(
                                  service.$3,
                                  style: TextStyle(
                                    fontSize: 11,
                                    color: Theme.of(context).hintColor,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
            ],
          ),
        ),
      if (_machineId == null)
        const SettingsNote('No machine is chosen.')
      else if (_connectors.value case final rows? when rows.isNotEmpty)
        PhoneSettingsSection(
          title: 'Connected',
          child: PhoneSettingsCard(
            children: [
              for (final connector in rows)
                PhoneSettingsTile(
                  title: '${connector.label} · ${connector.service}',
                  icon: Icons.link,
                ),
            ],
          ),
        ),
    ],
  );
}
