import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../phone_motion.dart';
import '../pairing/pairing_screen.dart';
import '../rust/api.dart' as api;
import 'chat_input_page.dart';
import 'phone_preferences.dart';
import 'settings_widgets.dart';
import 'phone_settings_shell.dart';
import 'focus_settings_dialog.dart';
import 'settings_disclosure.dart';
import 'phone_settings_detail.dart' show SettingsRead;

/// General & profile, the first settings page. The web page in
/// frontends/graphical/shared/src/features/settings/general.rs is the spec.
class GeneralProfilePage extends StatefulWidget {
  const GeneralProfilePage({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.onOpenConnectedMachines,
  });

  final KantoBridge bridge;

  /// The machine whose account is shown, or null when no machine is chosen.
  final String? machineId;

  final VoidCallback onOpenConnectedMachines;

  @override
  State<GeneralProfilePage> createState() => _GeneralProfilePageState();
}

class _GeneralProfilePageState extends State<GeneralProfilePage> {
  final _machines = SettingsRead<List<api.MachineSummary>>();
  final _accountRead = SettingsRead<api.AccountStatus>();
  final _addresses = <String, String>{};
  final _feedback = PhoneSettingsFeedback();
  api.DeviceProfileInfo? _profile;
  api.AccountStatus? get _account => _accountRead.value;

  bool _editingPassword = false;
  bool _savingPassword = false;
  bool _passwordFailed = false;
  String? _passwordMessage;
  final _currentPassword = TextEditingController();
  final _newPassword = TextEditingController();
  final _repeatPassword = TextEditingController();

  @override
  void initState() {
    super.initState();
    _loadProfile();
    _loadMachines();
    _loadAccount();
  }

  @override
  void didUpdateWidget(GeneralProfilePage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge) {
      _addresses.clear();
      _machines.cancel(clear: true);
      _loadMachines();
    }
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _accountRead.cancel(clear: true);
      _editingPassword = false;
      _savingPassword = false;
      _passwordMessage = null;
      _currentPassword.clear();
      _newPassword.clear();
      _repeatPassword.clear();
      _loadAccount();
    }
  }

  @override
  void dispose() {
    _machines.cancel();
    _accountRead.cancel();
    _currentPassword.dispose();
    _newPassword.dispose();
    _repeatPassword.dispose();
    super.dispose();
  }

  Future<void> _loadProfile() async {
    final profile = await _read(widget.bridge.deviceProfile);
    if (mounted) setState(() => _profile = profile);
  }

  void _loadMachines() {
    final bridge = widget.bridge;
    _machines.load(() async => List.of(await bridge.pairedMachines()), () {
      final ids = _machines.value!.map((machine) => machine.id).toSet();
      _addresses.removeWhere((id, _) => !ids.contains(id));
      setState(() {});
    });
  }

  Future<void> _loadAccount() async {
    final machineId = widget.machineId;
    final bridge = widget.bridge;
    if (machineId == null) return;
    await _accountRead.load(
      () => bridge.accountStatus(machineId),
      () => setState(() {}),
    );
  }

  /// A failed read leaves its row showing the fallback text.
  Future<T?> _read<T>(Future<T> Function() read) async {
    try {
      return await read();
    } catch (_) {
      return null;
    }
  }

  Future<void> _pair() async {
    await Navigator.of(context).push<void>(
      PageRouteBuilder<void>(
        transitionDuration: phoneMotionDuration(context, 140),
        reverseTransitionDuration: Duration.zero,
        pageBuilder: (context, animation, secondaryAnimation) => Scaffold(
          appBar: AppBar(title: const Text('Pair a machine')),
          body: PairingScreen(
            bridge: widget.bridge,
            onPaired: (_) => Navigator.of(context).pop(),
          ),
        ),
        transitionsBuilder: (context, animation, secondaryAnimation, child) =>
            FadeTransition(
              opacity: animation.drive(CurveTween(curve: Curves.easeOut)),
              child: child,
            ),
      ),
    );
    if (mounted) _loadMachines();
  }

  Future<void> _renameDevice() async {
    final saved = await showModalBottomSheet<api.DeviceProfileInfo>(
      context: context,
      isScrollControlled: true,
      builder: (_) =>
          _RenameSheet(bridge: widget.bridge, current: _profile?.name ?? ''),
    );
    if (saved != null && mounted) setState(() => _profile = saved);
  }

  /// Reads the status again before the form opens, since another client may have
  /// set a password since this page loaded.
  Future<void> _startPassword() async {
    final machineId = widget.machineId;
    final bridge = widget.bridge;
    await _loadAccount();
    if (!mounted ||
        widget.machineId != machineId ||
        widget.bridge != bridge ||
        _account == null) {
      return;
    }
    setState(() {
      _editingPassword = true;
      _passwordMessage = null;
    });
  }

  Future<void> _savePassword() async {
    final machineId = widget.machineId;
    final account = _account;
    final bridge = widget.bridge;
    if (machineId == null || account == null || _savingPassword) return;
    bool stillHere() =>
        mounted && widget.machineId == machineId && widget.bridge == bridge;
    setState(() {
      _savingPassword = true;
      _passwordMessage = null;
    });
    try {
      await bridge.saveOwnerPassword(
        machineId: machineId,
        currentPassword: account.hasPassword ? _currentPassword.text : null,
        password: _newPassword.text,
        repeat: _repeatPassword.text,
      );
      if (!stillHere()) return;
      _accountRead.cancel();
      _currentPassword.clear();
      _newPassword.clear();
      _repeatPassword.clear();
      setState(() {
        _savingPassword = false;
        _editingPassword = false;
        _passwordFailed = false;
        _passwordMessage = 'Password saved.';
        _accountRead.value = api.AccountStatus(
          username: account.username,
          hasPassword: true,
        );
      });
    } catch (_) {
      if (!stillHere()) return;
      setState(() {
        _savingPassword = false;
        _passwordFailed = true;
        _passwordMessage = "Couldn't save the password. Try again.";
      });
      // A refused save may mean another client changed the password, so the
      // status is read again.
      await _loadAccount();
    }
  }

  void _clearPasswordFeedback(String _) {
    if (_passwordMessage != null) setState(() => _passwordMessage = null);
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final machines = _machines.value ?? const <api.MachineSummary>[];
    final profile = _profile;
    final account = _account;
    final hasPassword = account?.hasPassword ?? false;
    final canStartPassword =
        account != null && !_savingPassword && !_editingPassword;
    final preferences = PhonePreferencesScope.of(context);
    Future<void> save(api.DevicePreferences next) =>
        _feedback.save(context, preferences, next);
    final values = preferences.value;
    return Scaffold(
      backgroundColor: focusSettingsBackground(context),
      appBar: PhoneSettingsHeader(
        title: 'General',
        backgroundColor: focusSettingsBackground(context),
      ),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.fromLTRB(11, 14, 11, 24),
          children: [
            PhoneSettingsSection(
              title: 'Machines',
              child: PhoneSettingsCard(
                children: [
                  for (final machine in machines)
                    Column(
                      key: ValueKey(machine.id),
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        InkWell(
                          onTap: widget.onOpenConnectedMachines,
                          child: Padding(
                            padding: const EdgeInsets.all(11),
                            child: Row(
                              children: [
                                Expanded(
                                  child: Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.start,
                                    children: [
                                      Text(
                                        machine.label,
                                        style: const TextStyle(
                                          fontSize: 14,
                                          height: 1.5,
                                        ),
                                      ),
                                      if (machine.id != widget.machineId) ...[
                                        const SizedBox(height: 4),
                                        Text(
                                          'Paired',
                                          style: TextStyle(
                                            fontSize: 11,
                                            height: 1.5,
                                            color: colors.textMuted,
                                          ),
                                        ),
                                      ],
                                    ],
                                  ),
                                ),
                                if (machine.id == widget.machineId)
                                  const Icon(Icons.check, size: 14),
                              ],
                            ),
                          ),
                        ),
                        SettingsDisclosure(
                          title: 'Address',
                          indent: 16,
                          children: [
                            _MachineAddress(
                              bridge: widget.bridge,
                              machineId: machine.id,
                              cached: () => _addresses[machine.id],
                              onRead: (address) =>
                                  _addresses[machine.id] = address,
                            ),
                          ],
                        ),
                      ],
                    ),
                  _AddRemoteMachine(onTap: _pair),
                ],
              ),
            ),
            if (values != null)
              PhoneSettingsSection(
                title: 'Chat',
                child: PhoneSettingsCard(
                  children: [
                    Padding(
                      padding: const EdgeInsets.all(12),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          Text(
                            'Send with',
                            style: TextStyle(
                              color: colors.textPrimary,
                              fontSize: 13,
                            ),
                          ),
                          const SizedBox(height: 10),
                          PhoneSettingsChoices<api.PhoneSendShortcut>(
                            fontSize: 11,
                            value: values.sendShortcut,
                            options: const [
                              (api.PhoneSendShortcut.enter, 'Enter'),
                              (
                                api.PhoneSendShortcut.controlEnter,
                                'Ctrl+Enter',
                              ),
                            ],
                            onChanged: (value) =>
                                save(values.copyWith(sendShortcut: value)),
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            if (values != null)
              SettingsDisclosure(
                title: 'Clipboard',
                children: [
                  PhoneSettingsCard(
                    children: [
                      SettingsSwitchRow(
                        title: 'Allow app copy actions',
                        value: values.clipboardCopy,
                        onChanged: (value) =>
                            save(values.copyWith(clipboardCopy: value)),
                      ),
                    ],
                  ),
                ],
              ),
            SettingsDisclosure(
              title: 'More settings',
              children: [
                SettingsRow(
                  label: 'Connected machines',
                  compact: true,
                  onTap: widget.onOpenConnectedMachines,
                ),
                if (values != null)
                  PhoneSettingsCard(
                    children: [
                      SettingsSwitchRow(
                        title: 'Show stats',
                        note:
                            'Time to first token, tokens and cache use under the composer',
                        value: values.showStats,
                        onChanged: (value) =>
                            save(values.copyWith(showStats: value)),
                      ),
                      SettingsSwitchRow(
                        title: 'Context sent to the model',
                        note:
                            'Show instructions and added context in the conversation',
                        value: values.showContextInjection,
                        onChanged: (value) =>
                            save(values.copyWith(showContextInjection: value)),
                      ),
                      SettingsRow(
                        label: 'Chat & input',
                        onTap: () => Navigator.of(context).push<void>(
                          PhoneSettingsRoute<void>(
                            builder: (_) => ChatInputPage(
                              bridge: widget.bridge,
                              machineId: widget.machineId,
                              onOpenConnectedMachines:
                                  widget.onOpenConnectedMachines,
                            ),
                            reducedMotion: phoneSettingsReducedMotion(context),
                          ),
                        ),
                      ),
                    ],
                  ),
                const SettingsSectionTitle('App'),
                _DeviceRow(
                  name: profile?.name ?? 'Name this device',
                  onTap: _renameDevice,
                ),
                const SettingsNote(
                  'Saved on this device and shared with paired machines.',
                ),
                if (account?.username case final username?)
                  SettingsFact(label: 'Signed in as', value: username),
                const SettingsSectionTitle('Password'),
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 12),
                  child: Align(
                    alignment: Alignment.centerLeft,
                    child: OutlinedButton(
                      onPressed: canStartPassword ? _startPassword : null,
                      child: Text(
                        hasPassword ? 'Change password' : 'Set password',
                      ),
                    ),
                  ),
                ),
                if (_editingPassword) ...[
                  if (hasPassword)
                    _PasswordField(
                      controller: _currentPassword,
                      onChanged: _clearPasswordFeedback,
                      enabled: !_savingPassword,
                      label: 'Current password',
                    ),
                  _PasswordField(
                    controller: _newPassword,
                    onChanged: _clearPasswordFeedback,
                    enabled: !_savingPassword,
                    label: 'New password',
                  ),
                  _PasswordField(
                    controller: _repeatPassword,
                    onChanged: _clearPasswordFeedback,
                    enabled: !_savingPassword,
                    label: 'Repeat new password',
                  ),
                  Padding(
                    padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
                    child: Align(
                      alignment: Alignment.centerLeft,
                      child: FilledButton(
                        onPressed: _savingPassword ? null : _savePassword,
                        child: Text(
                          _savingPassword ? 'Saving…' : 'Save password',
                        ),
                      ),
                    ),
                  ),
                ],
                if (_passwordMessage != null)
                  SettingsNote(_passwordMessage!, isError: _passwordFailed),
                SettingsRow(
                  label: 'Startup and connected machines',
                  onTap: widget.onOpenConnectedMachines,
                ),
                const SettingsFact(
                  label: 'Background work',
                  value:
                      'Work keeps running on its computer when you close this window',
                ),
                const SettingsNote(
                  'Notifications need the app to stay running and connected.',
                ),
                const SettingsNote(
                  'Android may stop the app in the background, so notifications can be delayed or missed.',
                ),
                const SettingsFact(
                  label: 'Interface language',
                  value: 'English',
                ),
                if (values != null)
                  PhoneSettingsSection(
                    title: 'Developer',
                    child: PhoneSettingsCard(
                      children: [
                        SettingsSwitchRow(
                          title: 'Developer mode',
                          note: 'Show extra diagnostics',
                          value: values.developerMode,
                          onChanged: (value) =>
                              save(values.copyWith(developerMode: value)),
                        ),
                      ],
                    ),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _AddRemoteMachine extends StatelessWidget {
  const _AddRemoteMachine({required this.onTap});

  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return TextButton(
      onPressed: onTap,
      style:
          TextButton.styleFrom(
            foregroundColor: colors.textPrimary,
            minimumSize: const Size(0, 64),
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
            alignment: Alignment.centerLeft,
            shape: const RoundedRectangleBorder(
              borderRadius: BorderRadius.vertical(bottom: Radius.circular(11)),
            ),
            enabledMouseCursor: SystemMouseCursors.click,
            animationDuration: Duration.zero,
            splashFactory: NoSplash.splashFactory,
          ).copyWith(
            overlayColor: const WidgetStatePropertyAll(Colors.transparent),
            backgroundColor: WidgetStateProperty.resolveWith(
              (states) =>
                  states.any(
                    (state) =>
                        state == WidgetState.hovered ||
                        state == WidgetState.focused ||
                        state == WidgetState.pressed,
                  )
                  ? colors.hover
                  : Colors.transparent,
            ),
          ),
      child: Row(
        children: [
          Container(
            width: 30,
            height: 30,
            decoration: BoxDecoration(
              color: colors.raised,
              borderRadius: BorderRadius.circular(8),
            ),
            child: const Icon(Icons.add, size: 16),
          ),
          const SizedBox(width: 12),
          const Expanded(
            child: Text(
              'Add remote machine',
              style: TextStyle(fontSize: 14, fontWeight: FontWeight.w500),
            ),
          ),
          Icon(Icons.chevron_right, color: colors.textMuted, size: 15),
        ],
      ),
    );
  }
}

/// The phone's name, with its initials, opening the rename sheet.
class _DeviceRow extends StatelessWidget {
  const _DeviceRow({required this.name, required this.onTap});

  final String name;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(12),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
        child: Row(
          children: [
            CircleAvatar(
              radius: 20,
              backgroundColor: colors.raised,
              child: Text(
                _initials(name),
                style: TextStyle(
                  color: colors.textPrimary,
                  fontSize: 14,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Text(
                name,
                style: TextStyle(color: colors.textPrimary, fontSize: 15.2),
              ),
            ),
            Icon(Icons.edit_outlined, color: colors.textMuted, size: 18),
          ],
        ),
      ),
    );
  }
}

String _initials(String name) {
  final words = name
      .split(RegExp(r'\s+'))
      .where((word) => word.isNotEmpty)
      .take(2);
  return words
      .map((word) => String.fromCharCode(word.runes.first).toUpperCase())
      .join();
}

class _MachineAddress extends StatefulWidget {
  const _MachineAddress({
    required this.bridge,
    required this.machineId,
    required this.cached,
    required this.onRead,
  });

  final KantoBridge bridge;
  final String machineId;
  final String? Function() cached;
  final ValueChanged<String> onRead;

  @override
  State<_MachineAddress> createState() => _MachineAddressState();
}

class _MachineAddressState extends State<_MachineAddress> {
  final _address = SettingsRead<String>();

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(_MachineAddress oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _load();
    }
  }

  void _load() {
    final bridge = widget.bridge;
    final id = widget.machineId;
    _address.value = widget.cached();
    _address.load(() async => (await bridge.diagnostics(id)).address, () {
      widget.onRead(_address.value!);
      setState(() {});
    });
  }

  @override
  void dispose() {
    _address.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final address = _address.value;
    return address == null
        ? const SizedBox.shrink()
        : Padding(
            padding: const EdgeInsets.all(11),
            child: SelectableText(
              address,
              style: const TextStyle(fontSize: 11),
            ),
          );
  }
}

/// A password entry with a label, hidden as it is typed.
class _PasswordField extends StatelessWidget {
  const _PasswordField({
    required this.controller,
    required this.label,
    required this.onChanged,
    required this.enabled,
  });

  final TextEditingController controller;
  final String label;
  final ValueChanged<String> onChanged;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
      child: TextField(
        controller: controller,
        obscureText: true,
        enabled: enabled,
        onChanged: onChanged,
        decoration: InputDecoration(
          labelText: label,
          isDense: true,
          border: const OutlineInputBorder(),
        ),
      ),
    );
  }
}

/// Edits the phone's name. Closing it with a saved profile returns that profile.
class _RenameSheet extends StatefulWidget {
  const _RenameSheet({required this.bridge, required this.current});

  final KantoBridge bridge;
  final String current;

  @override
  State<_RenameSheet> createState() => _RenameSheetState();
}

class _RenameSheetState extends State<_RenameSheet> {
  late final TextEditingController _name = TextEditingController(
    text: widget.current,
  );
  bool _saving = false;
  String? _error;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    setState(() {
      _saving = true;
      _error = null;
    });
    try {
      final saved = await widget.bridge.saveDeviceName(_name.text.trim());
      if (mounted) Navigator.of(context).pop(saved);
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _saving = false;
        _error = "Couldn't save this phone's name.";
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: EdgeInsets.fromLTRB(
        16,
        16,
        16,
        16 + MediaQuery.viewInsetsOf(context).bottom,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            'Device name',
            style: TextStyle(
              color: colors.textPrimary,
              fontSize: 17,
              fontWeight: FontWeight.w600,
            ),
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _name,
            autofocus: true,
            enabled: !_saving,
            decoration: const InputDecoration(
              labelText: 'Name',
              border: OutlineInputBorder(),
            ),
          ),
          if (_error != null)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text(
                _error!,
                style: TextStyle(color: colors.danger, fontSize: 13),
              ),
            ),
          const SizedBox(height: 12),
          FilledButton(
            onPressed: _saving ? null : _save,
            child: Text(_saving ? 'Saving…' : 'Save'),
          ),
        ],
      ),
    );
  }
}
