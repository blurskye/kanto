import 'dart:convert';

import 'package:flutter/material.dart';

import '../bridge.dart';
import '../phone_motion.dart';
import '../workspace/browser_profiles.dart';
import '../color_tokens.dart';
import 'phone_confirm_sheet.dart';
import 'phone_settings_detail.dart';
import 'phone_settings_dropdown.dart';

class BrowserProfilesPage extends StatelessWidget {
  const BrowserProfilesPage({super.key, required this.bridge, this.machineId});

  final KantoBridge bridge;
  final String? machineId;

  @override
  Widget build(BuildContext context) => _BrowserProfiles(
    key: ValueKey((bridge, machineId)), bridge: bridge, machineId: machineId,
  );
}

class _BrowserProfiles extends StatefulWidget {
  const _BrowserProfiles({super.key, required this.bridge, this.machineId});

  final KantoBridge bridge;
  final String? machineId;

  @override
  State<_BrowserProfiles> createState() => _BrowserProfilesState();
}

class _BrowserProfilesState extends State<_BrowserProfiles> {
  BrowserProfiles? _roster;
  bool _savingAgent = false;
  String? _agentError;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    final machine = widget.machineId;
    if (machine == null) return;
    try {
      final roster = BrowserProfiles.decode(await widget.bridge.phoneBrowserProfiles(machine));
      if (mounted) _publish(roster);
    } catch (_) {
      // Changes apply only to a roster read from this machine.
    }
  }

  void _publish(BrowserProfiles roster) {
    if ((_roster?.revision ?? -1) <= roster.revision) {
      setState(() => _roster = roster);
    }
  }

  Future<BrowserProfiles> _write(
    String action, Map<String, Object?> fields,
  ) async {
    final roster = BrowserProfiles.decode(await widget.bridge.phoneChangeBrowserProfiles(
      widget.machineId!, _roster!.change(action, fields),
    ));
    if (mounted) _publish(roster);
    return roster;
  }

  Future<void> _setAgent(String id) async {
    if (_savingAgent) return;
    setState(() {
      _savingAgent = true;
      _agentError = null;
    });
    try {
      await _write('set_agent', {'id': id.isEmpty ? null : id});
    } catch (_) {
      if (mounted) setState(() => _agentError = "Couldn't change the agent profile. Try again.");
      await _load();
    } finally {
      if (mounted) setState(() => _savingAgent = false);
    }
  }

  Future<void> _edit([SavedBrowserProfile? profile]) async {
    final roster = _roster;
    if (roster == null || _savingAgent) return;
    setState(() => _agentError = null);
    await showPhoneSheet<void>(
      context: context,
      builder: (_) => _ProfileEditor(
        profile: profile,
        roster: roster,
        write: _write,
      ),
    );
    if (mounted) _load();
  }

  @override
  Widget build(BuildContext context) {
    final roster = _roster;
    return PhoneSettingsDetail(
      title: 'Browser',
      referenceStyle: true,
      onRefresh: _load,
      children: [
        PhoneSettingsSection(
          title: 'Browsing',
          referenceStyle: true,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              PhoneSettingsCard(children: [
                PhoneSettingsTile(
                  title: 'Profiles',
                  subtitle: 'Each keeps its own cookies and sign-ins',
                  trailing: OutlinedButton(
                    onPressed: roster == null || _savingAgent ? null : () => _edit(),
                    child: const Text('Add profile'),
                  ),
                ),
                for (final profile in roster?.profiles ?? <SavedBrowserProfile>[])
                  PhoneSettingsTile(
                    title: profile.name,
                    trailing: Row(mainAxisSize: MainAxisSize.min, children: [
                      if (profile.id == roster?.defaultProfile)
                        Text(
                          'Default',
                          style: TextStyle(color: KantoColors.of(context).textMuted),
                        ),
                      const Icon(Icons.chevron_right, size: 16),
                    ]),
                    onTap: _savingAgent ? null : () => _edit(profile),
                  ),
              ]),
              const SizedBox(height: 12),
              PhoneSettingsCard(children: [
                const PhoneSettingsTile(title: 'Agent profile'),
                Padding(
                  padding: const EdgeInsets.fromLTRB(11, 0, 11, 10),
                  child: PhoneSettingsDropdown<String>(
                    title: 'Agent profile',
                    initialValue: roster?.agentProfile ?? '',
                    items: [
                      const DropdownMenuItem(value: '', child: Text('Separate session (signed out)')),
                      for (final profile in roster?.profiles ?? <SavedBrowserProfile>[])
                        DropdownMenuItem(value: profile.id, child: Text(profile.name)),
                    ],
                    onChanged: roster == null || _savingAgent ? null : (id) {
                      if (id != null && id != (roster.agentProfile ?? '')) _setAgent(id);
                    },
                  ),
                ),
                if (_agentError case final error?)
                  Padding(padding: const EdgeInsets.all(11), child: _ProfileError(error)),
              ]),
            ],
          ),
        ),
      ],
    );
  }
}

class _ProfileEditor extends StatefulWidget {
  const _ProfileEditor({required this.profile, required this.roster, required this.write});

  final SavedBrowserProfile? profile;
  final BrowserProfiles roster;
  final Future<BrowserProfiles> Function(String, Map<String, Object?>) write;

  @override
  State<_ProfileEditor> createState() => _ProfileEditorState();
}

class _ProfileEditorState extends State<_ProfileEditor> {
  late BrowserProfiles _roster = widget.roster;
  late final _name = TextEditingController(text: widget.profile?.name);
  bool _pending = false;
  String? _error;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _save(String action, Map<String, Object?> fields) async {
    if (_pending) return;
    setState(() {
      _pending = true;
      _error = null;
    });
    try {
      final roster = await widget.write(action, fields);
      if (!mounted) return;
      setState(() {
        _pending = false;
        _roster = roster;
      });
      if (action != 'set_default') {
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) Navigator.of(context).pop();
        });
      }
    } catch (_) {
      if (mounted) {
        setState(() {
          _pending = false;
          _error = switch (action) {
            'delete' => "Couldn't delete the profile. Try again.",
            'set_default' => "Couldn't change the default profile. Try again.",
            _ => "Couldn't save the profile. Try again.",
          };
        });
      }
    }
  }

  Future<void> _confirmDelete(String id) async {
    setState(() => _error = null);
    final confirmed = await confirmPhoneAction(
      context: context,
      title: 'Delete ${widget.profile!.name}?',
      message: 'Its cookies, sign-ins and passwords are removed.',
      confirmLabel: 'Delete',
    );
    if (mounted && confirmed) await _save('delete', {'id': id});
  }

  @override
  Widget build(BuildContext context) {
    final profile = widget.profile;
    final id = profile?.id;
    final name = _name.text.trim();
    final valid = name.isNotEmpty && utf8.encode(name).length <= 64 &&
        !name.contains(RegExp(r'[\x00-\x1f\x7f-\x9f]'));
    return PopScope(
      canPop: !_pending,
      child: SingleChildScrollView(
        padding: EdgeInsets.fromLTRB(16, 16, 16, 16 + MediaQuery.viewInsetsOf(context).bottom),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(profile?.name ?? 'New profile', style: Theme.of(context).textTheme.titleMedium),
            const SizedBox(height: 12),
            TextField(
              controller: _name,
              enabled: !_pending,
              decoration: const InputDecoration(labelText: 'Name', hintText: 'Work'),
              onChanged: (_) => setState(() => _error = null),
            ),
            if (id != null) ...[
              const SizedBox(height: 12),
              PhoneSettingsCard(children: [
                PhoneSettingsTile(
                  title: 'Default profile',
                  trailing: _roster.defaultProfile == id
                      ? const Text('This is the default')
                      : OutlinedButton(
                          onPressed: _pending ? null : () => _save('set_default', {'id': id}),
                          child: const Text('Make default'),
                        ),
                ),
              ]),
            ],
            if (_error case final error?) _ProfileError(error),
            const SizedBox(height: 12),
            Row(children: [
              if (id != null && _roster.profiles.length > 1)
                TextButton(onPressed: _pending ? null : () => _confirmDelete(id), child: const Text('Delete')),
              const Spacer(),
              TextButton(onPressed: _pending ? null : () => Navigator.pop(context), child: const Text('Cancel')),
              FilledButton(
                onPressed: _pending || !valid || profile?.name == name ? null : () => _save(
                  id == null ? 'create' : 'rename', {'id': ?id, 'name': name},
                ),
                child: const Text('Save'),
              ),
            ]),
          ],
        ),
      ),
    );
  }
}

class _ProfileError extends StatelessWidget {
  const _ProfileError(this.message);
  final String message;

  @override
  Widget build(BuildContext context) => Semantics(
    liveRegion: true,
    child: Text(message, style: TextStyle(color: Theme.of(context).colorScheme.error)),
  );
}
