import 'package:flutter/material.dart';

import '../bridge.dart';
import 'focus_settings_dialog.dart' show focusSettingsBackground;
import '../color_tokens.dart';
import '../rust/api.dart' as api;
import 'settings_widgets.dart';
import 'phone_preferences.dart';
import 'phone_settings_shell.dart';
import 'phone_settings_detail.dart'
    show
        PhoneSettingsDetail,
        PhoneSettingsMachinePicker,
        PhoneSettingsEmpty,
        PhoneSettingsSwitch,
        SettingsRead;

/// Providers & accounts on this phone. A new connection
/// is offered for providers that take an API key; browser sign-in is not on the phone.
class ProviderAccountsPage extends StatefulWidget {
  const ProviderAccountsPage({
    super.key,
    required this.bridge,
    required this.machineId,
  });

  final KantoBridge bridge;

  /// The machine whose accounts are shown, or null when none is chosen.
  final String? machineId;

  @override
  State<ProviderAccountsPage> createState() => _ProviderAccountsPageState();
}

class _ProviderAccountsPageState extends State<ProviderAccountsPage> {
  late String? _machineId = widget.machineId;
  final _accounts = SettingsRead<api.AccountsPage>();
  final _feedback = PhoneSettingsFeedback();
  bool _changing = false;
  String _query = '';

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(ProviderAccountsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.machineId != widget.machineId ||
        !identical(oldWidget.bridge, widget.bridge)) {
      _selectMachine(widget.machineId);
    }
  }

  @override
  void dispose() {
    _accounts.cancel();
    super.dispose();
  }

  void _selectMachine(String? id) {
    _accounts.cancel(clear: true);
    _feedback.clear();
    setState(() {
      _machineId = id;
      _query = '';
      _changing = false;
    });
    _load();
  }

  Future<void> _load() async {
    final machineId = _machineId;
    final bridge = widget.bridge;
    if (machineId == null) return;
    await _accounts.load(
      () => bridge.providerAccountsPage(machineId),
      () => setState(() {}),
    );
  }

  Future<void> _change(Future<void> Function() action, String message) async {
    if (_changing) return;
    final finish = _feedback.begin(context);
    final machineId = _machineId;
    final bridge = widget.bridge;
    bool current() =>
        mounted && machineId == _machineId && identical(bridge, widget.bridge);
    setState(() => _changing = true);
    try {
      await action();
    } catch (_) {
      if (!current()) return;
      setState(() => _changing = false);
      finish(message);
      return;
    }
    if (!current()) return;
    setState(() => _changing = false);
    await _load();
  }

  void _toggle(api.ProviderAccountRow row) {
    final machineId = _machineId;
    final revision = row.revision;
    if (machineId == null || revision == null) return;
    _change(
      () => widget.bridge.setProviderAccountEnabled(
        machineId: machineId,
        providerId: row.providerId,
        accountId: row.accountId,
        label: row.label,
        enabled: !row.enabled,
        revision: revision,
      ),
      PhoneSettingsFeedback.saveFailure,
    );
  }

  Future<void> _remove(api.ProviderAccountRow row) async {
    final machineId = _machineId;
    if (machineId == null) return;
    final bridge = widget.bridge;
    _feedback.clear();
    final confirmed = await showModalBottomSheet<bool>(
      context: context,
      useSafeArea: true,
      showDragHandle: true,
      builder: (context) => Padding(
        padding: const EdgeInsets.fromLTRB(12, 0, 12, 12),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              'Remove ${row.label}?',
              style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
            ),
            const SizedBox(height: 16),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                TextButton(
                  onPressed: () => Navigator.of(context).pop(false),
                  child: const Text('Cancel'),
                ),
                const SizedBox(width: 8),
                FilledButton(
                  onPressed: () => Navigator.of(context).pop(true),
                  child: const Text('Remove'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
    if (confirmed != true ||
        !mounted ||
        machineId != _machineId ||
        !identical(bridge, widget.bridge)) {
      return;
    }
    await _change(
      () => bridge.deleteProviderAccount(
        machineId: machineId,
        providerId: row.providerId,
        accountId: row.accountId,
      ),
      "Couldn't remove the account. Try again.",
    );
  }

  Future<void> _add() async {
    final machineId = _machineId;
    if (machineId == null) return;
    final bridge = widget.bridge;
    _feedback.clear();
    final saved = await showModalBottomSheet<bool>(
      context: context,
      isScrollControlled: true,
      builder: (_) => _AddConnectionSheet(bridge: bridge, machineId: machineId),
    );
    if (saved == true &&
        mounted &&
        machineId == _machineId &&
        identical(bridge, widget.bridge)) {
      await _load();
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final page = _accounts.value;
    final query = _query.trim().toLowerCase();
    final rows = [
      for (final row in page?.accounts ?? const <api.ProviderAccountRow>[])
        if (query.isEmpty ||
            '${row.label} ${row.providerLabel}'.toLowerCase().contains(query))
          row,
    ];
    return PhoneSettingsDetail(
      referenceStyle: true,
      title: 'Providers & accounts',
      surfaceColor: focusSettingsBackground(context),
      machinePicker: PhoneSettingsMachinePicker(
        referenceStyle: true,
        bridge: widget.bridge,
        value: _machineId,
        onChanged: _changing ? null : _selectMachine,
      ),
      children: [
        if (_machineId == null)
          const SettingsNote('No machine is chosen.')
        else ...[
          TextField(
            onChanged: (value) {
              _feedback.clear();
              setState(() => _query = value);
            },
            decoration: InputDecoration(
              hintText: 'Search accounts',
              isDense: true,
              filled: false,
              constraints: const BoxConstraints.tightFor(height: 44),
              contentPadding: const EdgeInsets.symmetric(
                horizontal: 10,
                vertical: 12,
              ),
              hintStyle: TextStyle(color: colors.textMuted, fontSize: 14),
              border: OutlineInputBorder(
                borderRadius: BorderRadius.circular(12),
                borderSide: BorderSide(color: colors.border),
              ),
            ),
          ),
          const SizedBox(height: 8),
          Align(
            alignment: Alignment.centerLeft,
            child: FilledButton.icon(
              onPressed: _changing || page == null ? null : _add,
              icon: const Text('+'),
              label: const Text('Add connection'),
            ),
          ),
          const SizedBox(height: 36),
          if (page != null && rows.isEmpty)
            PhoneSettingsCard(
              children: [
                PhoneSettingsEmpty(
                  query.isEmpty ? 'No connections yet' : 'No accounts found.',
                ),
              ],
            ),
          if (rows.isNotEmpty)
            PhoneSettingsCard(
              children: [
                for (final row in rows)
                  _AccountRow(
                    row: row,
                    enabled: !_changing && row.canChange,
                    onToggle: () => _toggle(row),
                    onRemove: () => _remove(row),
                  ),
              ],
            ),
        ],
      ],
    );
  }
}

/// One account and the actions the shared rules allow.
class _AccountRow extends StatelessWidget {
  const _AccountRow({
    required this.row,
    required this.enabled,
    required this.onToggle,
    required this.onRemove,
  });

  final api.ProviderAccountRow row;
  final bool enabled;
  final VoidCallback onToggle;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  row.providerLabel,
                  style: TextStyle(color: colors.textPrimary, fontSize: 14),
                ),
                const SizedBox(height: 2),
                Text(
                  row.label,
                  style: TextStyle(color: colors.textMuted, fontSize: 13),
                ),
              ],
            ),
          ),
          PhoneSettingsSwitch(
            value: row.enabled,
            onChanged: enabled ? (_) => onToggle() : null,
          ),
          IconButton(
            tooltip: 'Remove ${row.label}',
            onPressed: enabled ? onRemove : null,
            icon: const Icon(Icons.delete_outline),
          ),
        ],
      ),
    );
  }
}

/// Starts an API-key connection. Closing it after a save returns true.
class _AddConnectionSheet extends StatefulWidget {
  const _AddConnectionSheet({required this.bridge, required this.machineId});

  final KantoBridge bridge;
  final String machineId;

  @override
  State<_AddConnectionSheet> createState() => _AddConnectionSheetState();
}

class _AddConnectionSheetState extends State<_AddConnectionSheet> {
  final _catalog = SettingsRead<List<api.ProviderChoice>>();
  final _feedback = PhoneSettingsFeedback();
  String? _providerId;
  final _label = TextEditingController();
  final _credential = TextEditingController();
  bool _saving = false;

  @override
  void initState() {
    super.initState();
    _loadProviders();
  }

  @override
  void dispose() {
    _catalog.cancel();
    _label.dispose();
    _credential.dispose();
    super.dispose();
  }

  Future<void> _loadProviders() => _catalog.load(
    widget.bridge.apiKeyProviders,
    () => setState(() {
      final providers = _catalog.value!;
      if (_providerId == null && providers.isNotEmpty) {
        _providerId = providers.first.id;
        if (_label.text.isEmpty) _label.text = providers.first.label;
      }
    }),
  );

  void _chooseProvider(api.ProviderChoice choice) {
    _feedback.clear();
    setState(() {
      if (_providerId != choice.id) _credential.clear();
      _providerId = choice.id;
      _label.text = choice.label;
    });
  }

  Future<void> _save() async {
    final providerId = _providerId;
    if (providerId == null || _saving) return;
    FocusScope.of(context).unfocus();
    final finish = _feedback.begin(context, aboveSheet: true);
    setState(() => _saving = true);
    try {
      await widget.bridge.connectApiKeyAccount(
        machineId: widget.machineId,
        providerId: providerId,
        label: _label.text.trim(),
        credential: _credential.text,
      );
    } catch (_) {
      if (!mounted) return;
      setState(() => _saving = false);
      finish("Couldn't sign in. Try again.");
      return;
    }
    if (mounted && ModalRoute.of(context)?.isCurrent == true) {
      Navigator.of(context).pop(true);
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final providers = _catalog.value;
    final canSave =
        !_saving && _providerId != null && _credential.text.trim().isNotEmpty;
    return SingleChildScrollView(
      padding: EdgeInsets.fromLTRB(
        12,
        16,
        12,
        16 + MediaQuery.viewInsetsOf(context).bottom,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            'New connection',
            style: TextStyle(
              color: colors.textPrimary,
              fontSize: 17,
              fontWeight: FontWeight.w600,
            ),
          ),
          const SizedBox(height: 12),
          if (providers != null)
            InputDecorator(
              decoration: const InputDecoration(
                labelText: 'Provider',
                border: OutlineInputBorder(),
              ),
              child: DropdownButton<String>(
                value: _providerId,
                isExpanded: true,
                underline: const SizedBox.shrink(),
                items: [
                  for (final choice in providers)
                    DropdownMenuItem<String>(
                      value: choice.id,
                      child: Text(choice.label),
                    ),
                ],
                onChanged: _saving
                    ? null
                    : (id) => _chooseProvider(
                        providers.firstWhere((choice) => choice.id == id),
                      ),
              ),
            ),
          const SizedBox(height: 12),
          TextField(
            controller: _label,
            enabled: !_saving,
            onChanged: (_) => _feedback.clear(),
            decoration: const InputDecoration(
              labelText: 'Connection label',
              border: OutlineInputBorder(),
            ),
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _credential,
            enabled: !_saving,
            obscureText: true,
            onChanged: (_) {
              _feedback.clear();
              setState(() {});
            },
            decoration: const InputDecoration(
              labelText: 'API credential',
              border: OutlineInputBorder(),
            ),
          ),
          const SizedBox(height: 12),
          FilledButton(
            onPressed: canSave ? _save : null,
            child: Text(_saving ? 'Saving…' : 'Save connection'),
          ),
        ],
      ),
    );
  }
}
