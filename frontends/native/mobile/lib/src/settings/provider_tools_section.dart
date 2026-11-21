import 'dart:convert';

import 'package:flutter/material.dart';

import '../bridge.dart';
import '../phone_motion.dart';
import 'phone_settings_detail.dart';
import 'phone_preferences.dart';

class ProviderToolsSection extends StatefulWidget {
  const ProviderToolsSection({
    super.key,
    required this.bridge,
    required this.machineId,
  });
  final KantoBridge bridge;
  final String machineId;
  @override
  State<ProviderToolsSection> createState() => _ProviderToolsSectionState();
}

class _ProviderToolsSectionState extends State<ProviderToolsSection> {
  final _tools = SettingsRead<List<dynamic>>();
  final _feedback = PhoneSettingsFeedback();
  bool _busy = false;
  bool _locked = false;
  int _resource = 0;
  int _selection = 0;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(ProviderToolsSection oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _resource++;
      _feedback.clear();
      _tools.cancel(clear: true);
      _busy = false;
      _locked = false;
      _load();
    }
  }

  @override
  void dispose() {
    _tools.cancel();
    _feedback.clear();
    super.dispose();
  }

  void _load() {
    final bridge = widget.bridge;
    final machineId = widget.machineId;
    _tools.load(
      () async => jsonDecode(await bridge.providerTools(machineId)) as List,
      () => setState(() => _locked = false),
    );
  }

  Future<void> _save(
    Map<String, dynamic> tool,
    String account,
    bool enabled,
  ) async {
    if (_busy || _locked) return;
    final resource = _resource;
    final finish = _feedback.begin(context);
    setState(() => _busy = true);
    try {
      await widget.bridge.updateProviderTool(
        widget.machineId,
        jsonEncode({
          'tool_name': tool['name'],
          'expected_account_id': tool['account_id'],
          'expected_enabled': tool['enabled'],
          'account_id': account,
          'enabled': enabled,
        }),
      );
    } catch (_) {
      if (!mounted || resource != _resource) return;
      _tools.cancel();
      setState(() {
        _selection++;
        _busy = false;
        _locked = true;
      });
      _load();
      finish(PhoneSettingsFeedback.saveFailure);
      return;
    }
    if (!mounted || resource != _resource) return;
    setState(() {
      _selection++;
      _busy = false;
      _locked = true;
    });
    _load();
  }

  @override
  Widget build(BuildContext context) {
    final tools = _tools.value;
    final visible = tools
        ?.where(
          (tool) =>
              (tool['accounts'] as List).isNotEmpty ||
              tool['account_id'] != null ||
              tool['enabled'] == true,
        )
        .toList();
    return PhoneSettingsSection(
      title: 'Provider tools',
      action: IconButton(
        tooltip: 'Refresh provider tools',
        onPressed: _busy
            ? null
            : () {
                _feedback.clear();
                _load();
              },
        icon: const Icon(Icons.refresh, size: 18),
      ),
      child: visible == null
          ? const SizedBox.shrink()
          : visible.isEmpty
          ? const PhoneSettingsCard(
              children: [
                PhoneSettingsEmpty(
                  'No provider tools',
                ),
              ],
            )
          : Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final provider
                    in visible.map((t) => t['provider_id']).toSet())
                  PhoneSettingsSection(
                    title:
                        visible.firstWhere(
                              (t) => t['provider_id'] == provider,
                            )['provider_label']
                            as String,
                    child: PhoneSettingsCard(
                      children: [
                        for (final raw in visible.where(
                          (t) => t['provider_id'] == provider,
                        ))
                          _row(raw as Map<String, dynamic>),
                      ],
                    ),
                  ),
              ],
            ),
    );
  }

  Widget _row(Map<String, dynamic> tool) {
    final accounts = tool['accounts'] as List;
    final pin = tool['account_id'] as String?;
    final String? eligible = pin == null
        ? (accounts.length == 1 ? accounts.single['id'] as String : null)
        : (accounts.any((a) => a['id'] == pin) ? pin : null);
    final enabled = tool['enabled'] as bool;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        PhoneSettingsTile(
          title:
              '${tool['label']}${tool['experimental'] == true ? ' · Experimental' : ''}',
          subtitle:
              '${tool['provider_label']}${eligible == null ? '' : ' · ${accounts.firstWhere((a) => a['id'] == eligible)['label']}'}',
          onTap: () {
            _feedback.clear();
            showPhoneDialog<void>(
              context: context,
              builder: (context) => AlertDialog(
                title: Text(tool['label'] as String),
                content: Text(
                  'Publisher: ${tool['provider_label']}. ${tool['description']}\nPermission: ${tool['authorization_policy']}\nChoose one account; pools aren’t supported.',
                ),
                actions: [
                  TextButton(
                    onPressed: () => Navigator.pop(context),
                    child: const Text('Close'),
                  ),
                ],
              ),
            );
          },
          trailing: PhoneSettingsSwitch(
            value: enabled,
            onChanged: _busy || _locked || eligible == null
                ? null
                : (value) => _save(tool, eligible, value),
          ),
        ),
        if (accounts.length > 1 || (accounts.length == 1 && eligible == null))
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 0, 12, 12),
            child: DropdownButtonFormField<String>(
              key: ValueKey((tool['name'], pin, eligible, _selection)),
              initialValue: eligible,
              isExpanded: true,
              decoration: InputDecoration(
                labelText:
                    'Connection for ${tool['label']} (${tool['provider_label']})',
                hintText: 'Choose',
              ),
              items: [
                for (final account in accounts)
                  DropdownMenuItem(
                    value: account['id'] as String,
                    child: Text(
                      account['label'] as String,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
              ],
              onChanged: _busy || _locked
                  ? null
                  : (value) => _save(tool, value!, enabled),
            ),
          ),
      ],
    );
  }
}
