import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import 'agents_page.dart';
import 'appearance_page.dart';
import 'about_page.dart';
import 'backup_import_page.dart';
import 'browser_profiles_page.dart';
import 'access_devices_page.dart';
import 'connectors_page.dart';
import 'connected_machines_page.dart';
import 'diagnostics_page.dart';
import 'context_memory_page.dart';
import 'general_profile_page.dart';
import 'pools_models_page.dart';
import 'provider_accounts_page.dart';
import 'quota_usage_page.dart';
import 'schedules_page.dart';
import 'secrets_page.dart';
import 'extensions_mcp_page.dart';
import 'editor_terminal_page.dart';
import 'storage_data_page.dart';
import 'network_proxies_page.dart';
import 'skills_page.dart';
import 'tools_permissions_page.dart';
import 'settings_widgets.dart';
import 'settings_icon.dart';
import 'focus_settings_dialog.dart' show focusSettingsBackground;
import 'phone_settings_shell.dart';
import 'model_overrides_page.dart';
import 'media_voice_page.dart';
import 'notifications_page.dart';
import 'shortcuts_page.dart';
import 'hooks_page.dart';

/// The Settings landing's sections and rows, in the order the phone web lists them.
const _sections = <(String, List<String>)>[
  ('You', ['General', 'Appearance', 'Notifications', 'Keyboard shortcuts']),
  (
    'AI & usage',
    [
      'Quota & usage',
      'Providers & accounts',
      'Pools & models',
      'Model overrides',
      'Agents',
      'Context & memory',
      'Media & voice',
    ],
  ),
  (
    'Tools & integrations',
    [
      'Tools & permissions',
      'Editor & terminal',
      'Extensions & MCP',
      'Skills',
      'Connectors',
      'Hooks',
      'Schedules',
      'Browser',
    ],
  ),
  (
    'Machine & security',
    ['Connected machines', 'Access & devices', 'Secrets', 'Network & proxies'],
  ),
  (
    'Data & maintenance',
    ['Storage & data', 'Import & export', 'Diagnostics', 'About & updates'],
  ),
];

/// The icon each landing row shows, as the web's settings list does.
const _icons = <String, IconData>{
  'General': Icons.settings_outlined,
  'Appearance': Icons.view_sidebar_outlined,
  'Notifications': Icons.notifications_none,
  'Keyboard shortcuts': Icons.keyboard_outlined,
  'Quota & usage': Icons.bar_chart,
  'Providers & accounts': Icons.power_outlined,
  'Pools & models': Icons.layers_outlined,
  'Model overrides': Icons.code,
  'Agents': Icons.smart_toy_outlined,
  'Context & memory': Icons.psychology_outlined,
  'Media & voice': Icons.image_outlined,
  'Tools & permissions': Icons.build_outlined,
  'Editor & terminal': Icons.terminal,
  'Browser': Icons.language,
  'Extensions & MCP': Icons.extension_outlined,
  'Skills': Icons.auto_awesome_outlined,
  'Connectors': Icons.link,
  'Hooks': Icons.hub_outlined,
  'Schedules': Icons.schedule,
  'Connected machines': Icons.computer,
  'Access & devices': Icons.devices,
  'Secrets': Icons.key_outlined,
  'Network & proxies': Icons.lan_outlined,
  'Storage & data': Icons.storage,
  'Import & export': Icons.download_outlined,
  'Diagnostics': Icons.monitor_heart_outlined,
  'About & updates': Icons.info_outline,
};

/// The phone settings index. Each section keeps its own page and backend calls.
class SettingsScreen extends StatefulWidget {
  const SettingsScreen({super.key, required this.bridge, this.machineId});

  final KantoBridge bridge;

  /// The machine whose account the General & profile page shows, or null when none is chosen.
  final String? machineId;

  @override
  State<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends State<SettingsScreen> {
  String _query = '';
  Animation<double>? _detailAnimation;

  Future<void> _open(String row) async {
    final route = PhoneSettingsRoute<void>(
      builder: (_) => _pageFor(row),
      reducedMotion: phoneSettingsReducedMotion(context),
    );
    final closed = Navigator.of(context).push<void>(route);
    setState(() => _detailAnimation = route.animation);
    await closed;
    if (mounted) setState(() => _detailAnimation = null);
  }

  Widget _pageFor(String row) {
    if (row == 'Browser') {
      return BrowserProfilesPage(bridge: widget.bridge, machineId: widget.machineId);
    }
    if (row == 'General') {
      return GeneralProfilePage(
        bridge: widget.bridge,
        machineId: widget.machineId,
        onOpenConnectedMachines: () => Navigator.of(context).push<void>(
          PhoneSettingsRoute<void>(
            builder: (_) => ConnectedMachinesPage(bridge: widget.bridge),
            reducedMotion: phoneSettingsReducedMotion(context),
          ),
        ),
      );
    }
    if (row == 'Model overrides') {
      return ModelOverridesPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    if (row == 'Appearance') return AppearancePage(bridge: widget.bridge);
    if (row == 'Pools & models') {
      return PoolsModelsPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    if (row == 'Agents') {
      return AgentsPage(bridge: widget.bridge, machineId: widget.machineId);
    }
    if (row == 'Tools & permissions') {
      return ToolsPermissionsPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    if (row == 'Quota & usage') {
      return QuotaUsagePage(bridge: widget.bridge, machineId: widget.machineId);
    }
    if (row == 'Context & memory') {
      return ContextMemoryPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    if (row == 'Media & voice') {
      return MediaVoicePage(bridge: widget.bridge, machineId: widget.machineId);
    }
    if (row == 'Notifications') {
      return const NotificationsPage();
    }
    if (row == 'Keyboard shortcuts') {
      return ShortcutsPage(bridge: widget.bridge);
    }
    if (row == 'Editor & terminal') {
      return EditorTerminalPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    if (row == 'Hooks') {
      return HooksPage(bridge: widget.bridge, machineId: widget.machineId);
    }
    if (row == 'Connected machines') {
      return ConnectedMachinesPage(bridge: widget.bridge);
    }
    if (row == 'Access & devices') {
      return AccessDevicesPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    if (row == 'Diagnostics') {
      return DiagnosticsPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    if (row == 'About & updates') {
      return AboutUpdatesPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    if (row == 'Storage & data') {
      return StorageDataPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    if (row == 'Schedules') {
      return SchedulesPage(bridge: widget.bridge, machineId: widget.machineId);
    }
    if (row == 'Skills') {
      return SkillsPage(bridge: widget.bridge, machineId: widget.machineId);
    }
    if (row == 'Extensions & MCP') {
      return ExtensionsMcpPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    if (row == 'Connectors') {
      return ConnectorsPage(bridge: widget.bridge, machineId: widget.machineId);
    }
    if (row == 'Providers & accounts') {
      return ProviderAccountsPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    if (row == 'Secrets') {
      return SecretsPage(bridge: widget.bridge, machineId: widget.machineId);
    }
    if (row == 'Network & proxies') {
      return NetworkProxiesPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    if (row == 'Import & export') {
      return BackupImportPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
      );
    }
    return SettingsPage(title: row);
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final query = _query.trim().toLowerCase();
    bool visible(String row) =>
        (query.isNotEmpty ||
            !const {
              'Skills',
              'Schedules',
              'Access & devices',
              'Diagnostics',
            }.contains(row)) &&
        query.split(RegExp(r'\s+')).every(row.toLowerCase().contains);
    final page = Scaffold(
      backgroundColor: focusSettingsBackground(context),
      appBar: PhoneSettingsHeader(
        referenceStyle: true,
        backgroundColor: focusSettingsBackground(context),
        search: TextField(
          onChanged: (value) => setState(() => _query = value),
          style: TextStyle(color: colors.textPrimary, fontSize: 14),
          decoration: InputDecoration(
            hintText: 'Search settings',
            constraints: const BoxConstraints.tightFor(height: 44),
            isDense: true,
            filled: true,
            fillColor: colors.raised,
            contentPadding: const EdgeInsets.symmetric(
              horizontal: 10,
              vertical: 10,
            ),
            prefixIcon: Icon(Icons.search, size: 18, color: colors.textMuted),
            prefixIconConstraints: const BoxConstraints(minWidth: 34),
            border: OutlineInputBorder(
              borderRadius: BorderRadius.circular(10),
              borderSide: BorderSide.none,
            ),
            enabledBorder: OutlineInputBorder(
              borderRadius: BorderRadius.circular(10),
              borderSide: BorderSide.none,
            ),
            focusedBorder: OutlineInputBorder(
              borderRadius: BorderRadius.circular(10),
              borderSide: BorderSide(color: colors.textPrimary),
            ),
          ),
        ),
      ),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.fromLTRB(11, 14, 11, 24),
          children: [
            if (!_sections.any((section) => section.$2.any(visible)))
              const SettingsNote('No settings found'),
            for (final (title, rows) in _sections)
              if (rows.any(visible))
                Padding(
                  padding: const EdgeInsets.only(bottom: 20),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Padding(
                        padding: const EdgeInsets.fromLTRB(10, 0, 0, 6),
                        child: Text(
                          title,
                          style: TextStyle(
                            color: colors.textMuted,
                            fontSize: 11,
                            height: 14 / 11,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                      ),
                      PhoneSettingsCard(
                        iconRows: true,
                        children: [
                          for (final row in rows)
                            if (visible(row))
                              SettingsRow(
                                label: row,
                                compact: true,
                                icon: SettingsIcon.paths.containsKey(row)
                                    ? null
                                    : _icons[row],
                                iconWidget: SettingsIcon.paths.containsKey(row)
                                    ? SettingsIcon(row)
                                    : null,
                                onTap: () => _open(row),
                              ),
                        ],
                      ),
                    ],
                  ),
                ),
          ],
        ),
      ),
    );
    final animation = _detailAnimation ?? kAlwaysDismissedAnimation;
    return AnimatedBuilder(
      animation: animation,
      child: page,
      builder: (context, child) => FractionalTranslation(
        translation: Offset(
          -.24 * phoneSettingsEase.transform(animation.value),
          0,
        ),
        child: child,
      ),
    );
  }
}
