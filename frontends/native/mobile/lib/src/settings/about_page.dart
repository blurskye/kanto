import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../composer/choice_page.dart' show ComposerActionToast;
import '../icons.dart';
import '../phone_motion.dart';
import 'settings_icon.dart';
import 'diagnostics_page.dart';
import 'focus_settings_dialog.dart';
import 'phone_settings_detail.dart';
import 'settings_form_dialog.dart';
import 'settings_widgets.dart';

class AboutUpdatesPage extends StatefulWidget {
  const AboutUpdatesPage({
    super.key,
    required this.bridge,
    required this.machineId,
  });

  final KantoBridge bridge;
  final String? machineId;

  @override
  State<AboutUpdatesPage> createState() => _AboutUpdatesPageState();
}

class _AboutUpdatesPageState extends State<AboutUpdatesPage> {
  Map<String, dynamic>? _metadata;
  Map<String, dynamic>? _check;
  final _toast = ComposerActionToast();
  Timer? _metadataRetry;
  Timer? _licenceRetry;
  Completer<void>? _licenceDelay;
  int _resource = 0;
  int _metadataRead = 0;
  bool _checked = false;
  String? _operationId;
  String? _status;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(covariant AboutUpdatesPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _resource++;
      _cancelLicenceRead();
      _toast.clear();
      _metadata = null;
      _check = null;
      _operationId = null;
      _status = null;
      _checked = false;
      _busy = false;
      _load();
    }
  }

  @override
  void dispose() {
    _metadataRetry?.cancel();
    _cancelLicenceRead();
    _toast.clear();
    super.dispose();
  }

  void _cancelLicenceRead() {
    _licenceRetry?.cancel();
    final delay = _licenceDelay;
    _licenceDelay = null;
    if (delay != null && !delay.isCompleted) delay.complete();
  }

  bool _current(int resource) => mounted && _resource == resource;

  Future<void> _load({bool explicit = false}) async {
    _metadataRetry?.cancel();
    final request = ++_metadataRead;
    final machine = widget.machineId;
    if (machine == null) return;
    if (explicit) _toast.clear();
    await _readMetadata(machine, request, 1, explicit: explicit);
  }

  Future<void> _readMetadata(
    String machine,
    int request,
    int delay, {
    bool explicit = false,
  }) async {
    bool current() => mounted && _metadataRead == request;
    try {
      final value =
          jsonDecode(await widget.bridge.updateSettings(machine))
              as Map<String, dynamic>;
      if (current()) {
        setState(() => _metadata = value);
        if (explicit) _toast.clear();
      }
    } catch (_) {
      if (!current()) return;
      if (mounted && explicit) _toast.show(context, "Couldn't check.");
      _metadataRetry = Timer(Duration(seconds: delay), () {
        unawaited(_readMetadata(machine, request, delay < 16 ? delay * 2 : 30));
      });
    }
  }

  Future<void> _run(Future<void> Function(int resource) action) async {
    if (_busy) return;
    final resource = _resource;
    _toast.clear();
    setState(() => _busy = true);
    try {
      await action(resource);
    } catch (_) {
      if (mounted && _resource == resource) {
        _toast.show(context, "Couldn't check.");
      }
    } finally {
      if (_current(resource)) setState(() => _busy = false);
    }
  }

  Future<void> _checkUpdate() => _run((resource) async {
    setState(() => _checked = true);
    final value =
        jsonDecode(
              await widget.bridge.checkServerUpdate(
                widget.machineId!,
                _metadata!['revision'] as int,
              ),
            )
            as Map<String, dynamic>;
    if (_current(resource)) setState(() => _check = value);
  });

  void _updateBlocked() => _toast.show(context, "Couldn't update. Try again.");

  void _outcome(Map<String, dynamic> outcome) {
    if (!mounted) return;
    setState(() {
      switch (outcome['state']) {
        case 'applied':
          _status = 'Updated to ${outcome['installed']['version']}.';
          _metadataRead++;
          _metadataRetry?.cancel();
          _metadata = {..._metadata!, 'daemon': outcome['installed']};
          _check = null;
          _operationId = null;
        case 'blocked':
          _status = null;
          _check = null;
          _operationId = null;
        default:
          _status = null;
      }
    });
  }

  Future<void> _review() => _run((resource) async {
    final machine = widget.machineId!;
    final bridge = widget.bridge;
    final candidate = _check!;
    final preview =
        jsonDecode(
              await bridge.previewServerUpdate(
                machine,
                _metadata!['revision'] as int,
                candidate['candidate_id'] as String,
              ),
            )
            as Map<String, dynamic>;
    if (!mounted || _resource != resource) return;
    var blocked = false;
    await showPhoneSheet<bool>(
      context: context,
      builder: (_) => SettingsFormDialog(
        title: 'Update server to ${candidate['candidate']['version']}',
        subtitle: 'Server restarts; the Kanto app reconnects',
        controllers: const [],
        saveLabel: 'Update server',
        onFailure: () {
          if (mounted) setState(() => _status = null);
        },
        fields: [
          PhoneSettingsCard(
            children: [
              PhoneSettingsTile(
                title: 'Version',
                subtitle: candidate['candidate']['version'] as String,
              ),
            ],
          ),
        ],
        onSave: preview['can_apply'] != true
            ? null
            : () async {
                if (!_current(resource) || _operationId != null) return;
                // Remember an uncertain operation; only Check can look it up.
                final operation =
                    'phone-update-${DateTime.now().microsecondsSinceEpoch}';
                setState(() {
                  _operationId = operation;
                  _status = null;
                });
                final result =
                    jsonDecode(
                          await bridge.applyServerUpdate(
                            machine,
                            jsonEncode({
                              'operation_id': operation,
                              'expected_revision':
                                  preview['expected_revision'],
                              'preview_id': preview['preview_id'],
                              'candidate_id': preview['candidate_id'],
                            }),
                          ),
                        )
                        as Map<String, dynamic>;
                if (!_current(resource)) return;
                if (!const ['accepted', 'applied', 'blocked'].contains(result['state'])) {
                  throw const FormatException();
                }
                blocked = result['state'] == 'blocked';
                _outcome(result);
              },
      ),
    );
    if (mounted && _resource == resource && blocked) {
      _updateBlocked();
    }
  });

  Future<void> _licences() => _run((resource) async {
    final machine = widget.machineId!;
    final bridge = widget.bridge;
    Future<Map<String, dynamic>> read() async =>
        jsonDecode(await bridge.serverLicences(machine))
            as Map<String, dynamic>;
    Map<String, dynamic> value;
    try {
      value = await read();
    } catch (_) {
      if (!_current(resource)) return;
      final delay = _licenceDelay = Completer<void>();
      _licenceRetry = Timer(const Duration(seconds: 1), delay.complete);
      await delay.future;
      if (!_current(resource)) return;
      _licenceDelay = null;
      value = await read();
    }
    if (!mounted || _resource != resource) return;
    final notices = ValueNotifier(value['notices'] as List<dynamic>);
    var open = true;
    void retry(int delay) {
      _licenceRetry = Timer(Duration(seconds: delay), () async {
        try {
          final next = await read();
          if (!open || !_current(resource)) return;
          final received = next['notices'] as List<dynamic>;
          if (next['complete'] == true) {
            notices.value = received;
            return;
          }
          notices.value = [
            ...notices.value,
            for (final notice in received)
              if (!notices.value.any(
                (old) =>
                    old['package'] == notice['package'] &&
                    old['version'] == notice['version'] &&
                    old['expression'] == notice['expression'],
              ))
                notice,
          ];
        } catch (_) {}
        if (open && _current(resource)) retry(delay < 16 ? delay * 2 : 30);
      });
    }

    if (value['complete'] != true) retry(1);
    await showPhoneSheet<void>(
      context: context,
      builder: (_) => ValueListenableBuilder<List<dynamic>>(
        valueListenable: notices,
        builder: (_, values, _) => SettingsFormDialog(
          title: 'Licences',
          controllers: const [],
          fields: [
            for (final notice in values)
              ExpansionTile(
                title: Text(
                  '${notice['package']} ${notice['version']} · ${notice['expression']}',
                  style: const TextStyle(fontSize: 12),
                ),
                children: [
                  SelectableText(notice['notice'] as String),
                  OutlinedButton(
                    onPressed: () => Clipboard.setData(
                      ClipboardData(text: notice['notice'] as String),
                    ),
                    child: const Text('Copy'),
                  ),
                ],
              ),
            OutlinedButton(
              onPressed: () =>
                  showLicensePage(context: context, applicationName: 'Kanto'),
              child: const Text('This app'),
            ),
          ],
        ),
      ),
    );
    open = false;
    if (_current(resource)) _cancelLicenceRead();
    notices.dispose();
  });

  @override
  Widget build(BuildContext context) {
    final metadata = _metadata;
    final manual = metadata?['update_support']['state'] == 'manual';
    final state = _check?['state'];
    const appVersion = '0.1.0';
    final serverVersion = metadata?['daemon']['version'] as String?;
    final colors = KantoColors.of(context);
    return PhoneSettingsDetail(
      title: 'About & updates',
      referenceStyle: true,
      surfaceColor: focusSettingsBackground(context),
      onRefresh: _busy ? null : () => _load(explicit: true),
      children: [
        if (widget.machineId == null)
          const SettingsNote('No machine is chosen.'),
        ...[
          PhoneSettingsSection(
            title: 'Update server',
            referenceStyle: true,
            titleSize: 13,
            bottomSpacing: 8,
            child: PhoneSettingsCard(
              children: [
                PhoneSettingsTile(
                  referenceStyle: true,
                  title: state == 'current'
                      ? "You're up to date"
                      : state == 'unavailable' || manual
                      ? 'No update for this install'
                      : state == 'available'
                      ? 'Version ${_check!['candidate']['version']} is available'
                      : 'Kanto server',
                  subtitle: serverVersion == null
                      ? null
                      : '${state == 'available' ? 'You have' : 'Version'} $serverVersion',
                  iconWidget: const SettingsIcon('Import & export'),
                  trailing: OutlinedButton(
                    onPressed:
                        _busy ||
                            _operationId != null ||
                            widget.machineId == null
                        ? null
                        : state == 'available'
                        ? _review
                        : manual || metadata == null
                        ? () => _load(explicit: true)
                        : _checkUpdate,
                    child: Text(
                      _busy
                          ? 'Checking…'
                          : state == 'available'
                          ? 'Review'
                          : manual || metadata == null
                          ? 'Refresh'
                          : _checked
                          ? 'Check again'
                          : 'Check for updates',
                    ),
                  ),
                ),
                if (_operationId != null)
                  PhoneSettingsTile(
                    title: "The last update wasn't confirmed",
                    subtitle: "It won't run again by itself",
                    trailing: OutlinedButton(
                      onPressed: _busy
                          ? null
                          : () => _run((resource) async {
                              final result =
                                  jsonDecode(
                                        await widget.bridge.serverUpdateStatus(
                                          widget.machineId!,
                                          _operationId!,
                                        ),
                                      )
                                      as Map<String, dynamic>;
                              if (!mounted || _resource != resource) return;
                              _outcome(result);
                              if (result['state'] == 'blocked') {
                                _updateBlocked();
                              }
                            }),
                      child: const Text('Check'),
                    ),
                  ),
              ],
            ),
          ),
          if (_status != null) SettingsNote(_status!),
          if (serverVersion != appVersion)
            PhoneSettingsSection(
              title: 'This app',
              referenceStyle: true,
              titleSize: 13,
              bottomSpacing: 8,
              child: PhoneSettingsCard(
                children: [
                  PhoneSettingsTile(
                    title: 'Version',
                    referenceStyle: true,
                    minimumHeight: 28,
                    trailing: Text(
                      appVersion,
                      style: TextStyle(fontSize: 12, color: colors.textMuted),
                    ),
                  ),
                ],
              ),
            ),
          DiagnosticsPage(
            bridge: widget.bridge,
            machineId: widget.machineId,
            embedded: true,
          ),
          PhoneSettingsCard(
            children: [
              TextButton(
                onPressed: _busy || widget.machineId == null ? null : _licences,
                style: ButtonStyle(
                  padding: const WidgetStatePropertyAll(EdgeInsets.zero),
                  mouseCursor: WidgetStatePropertyAll(
                    _busy
                        ? SystemMouseCursors.forbidden
                        : SystemMouseCursors.click,
                  ),
                  animationDuration: Duration.zero,
                  splashFactory: NoSplash.splashFactory,
                  overlayColor: const WidgetStatePropertyAll(
                    Colors.transparent,
                  ),
                  backgroundColor: WidgetStateProperty.resolveWith(
                    (states) =>
                        states.contains(WidgetState.hovered) ||
                            states.contains(WidgetState.focused)
                        ? colors.hover
                        : Colors.transparent,
                  ),
                  shape: WidgetStatePropertyAll(
                    RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(11),
                    ),
                  ),
                ),
                child: PhoneSettingsTile(
                  title: 'Licences',
                  referenceStyle: true,
                  subtitle: 'Open-source software in Kanto',
                  iconWidget: const WebIcon.fileCode(size: 16),
                  trailing: DefaultTextStyle.merge(
                    style: TextStyle(color: colors.textMuted),
                    child: const WebIcon.chevronRight(size: 14),
                  ),
                ),
              ),
            ],
          ),
        ],
      ],
    );
  }
}
