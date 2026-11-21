import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../composer/choice_page.dart' show ComposerActionToast;
import '../phone_motion.dart';
import 'phone_settings_detail.dart';
import 'focus_settings_dialog.dart';

/// Shows known checks and copies the original redacted report.
class DiagnosticsPage extends StatefulWidget {
  const DiagnosticsPage({
    super.key,
    required this.bridge,
    required this.machineId,
    this.embedded = false,
    this.initialBundle,
  });
  final KantoBridge bridge;
  final String? machineId;
  final bool embedded;
  final Map<String, dynamic>? initialBundle;

  @override
  State<DiagnosticsPage> createState() => _DiagnosticsPageState();
}

class _DiagnosticsPageState extends State<DiagnosticsPage> {
  late Map<String, dynamic>? _bundle = widget.initialBundle;
  final _toast = ComposerActionToast();
  int _resource = 0;
  bool _busy = false;

  Future<void> _check() async {
    final machine = widget.machineId;
    if (machine == null || _busy) return;
    final resource = _resource;
    bool current() => mounted && resource == _resource;
    _toast.clear();
    setState(() => _busy = true);
    try {
      final result =
          jsonDecode(await widget.bridge.diagnosticsBundle(machine))
              as Map<String, dynamic>;
      if (current()) {
        setState(() => _bundle = result);
      }
    } catch (_) {
      if (mounted && resource == _resource) {
        _toast.show(context, "Couldn't check. Try again.");
      }
    } finally {
      if (current()) setState(() => _busy = false);
    }
  }

  Future<void> _copy(Map<String, dynamic> bundle) async {
    final resource = _resource;
    _toast.clear();
    try {
      await Clipboard.setData(
        ClipboardData(text: const JsonEncoder.withIndent('  ').convert(bundle)),
      );
    } catch (_) {
      if (mounted && resource == _resource) {
        _toast.show(context, "Couldn't copy the report.");
      }
    }
  }

  @override
  void didUpdateWidget(covariant DiagnosticsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.machineId != widget.machineId ||
        oldWidget.bridge != widget.bridge) {
      _resource++;
      _toast.clear();
      _bundle = widget.initialBundle;
      _busy = false;
    }
  }

  @override
  void dispose() {
    _toast.clear();
    super.dispose();
  }

  String? _checkName(Object? value) => switch (value) {
    'Canonical SQLite' || 'Storage' => 'Storage',
    'Active work' => 'Active work',
    'Provider/connector reachability' => 'Connections',
    _ => null,
  };

  String? _checkState(Object? value) => switch (value) {
    'ready' || 'ok' => 'Done',
    'failed' => 'Failed',
    _ => null,
  };

  String? _eventState(Object? value) => switch (value) {
    'success' || 'saved' || 'applied' || 'verified' => 'Done',
    'failed' || 'failure' => 'Failed',
    _ => null,
  };

  String _eventName(Object? value) => switch (value) {
    'retention' => 'Storage limits',
    'cleanup' => 'Cleanup',
    'export' => 'Export',
    'import' => 'Import',
    'infrastructure' => 'Storage settings',
    _ => 'Activity',
  };

  String? _timestamp(BuildContext context, Object? value) {
    final time = switch (value) {
      int seconds => DateTime.fromMillisecondsSinceEpoch(
        seconds * 1000,
        isUtc: true,
      ),
      String date => DateTime.tryParse(date),
      _ => null,
    };
    if (time == null) return null;
    final local = time.toLocal();
    final strings = MaterialLocalizations.of(context);
    final clock = strings.formatTimeOfDay(
      TimeOfDay.fromDateTime(local),
      alwaysUse24HourFormat: MediaQuery.alwaysUse24HourFormatOf(context),
    );
    return '${strings.formatShortDate(local)}, $clock';
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final bundle = _bundle;
    final muted = TextStyle(color: colors.textMuted, fontSize: 12, height: 1.5);
    final checked = _timestamp(context, bundle?['observed_at']);
    final version = bundle == null
        ? null
        : [
            'Version ${bundle['runtime_version']}',
            if (checked != null) 'checked $checked',
          ].join(' · ');
    if (widget.embedded) {
      return PhoneSettingsSection(
        title: 'Diagnostics',
        referenceStyle: true,
        titleSize: 13,
        bottomSpacing: 26,
        action: Wrap(
          spacing: 8,
          runSpacing: 6,
          children: [
            OutlinedButton(
              onPressed: () => showPhoneSheet<void>(
                context: context,
                builder: (_) => SizedBox(
                  height: MediaQuery.sizeOf(context).height * .9,
                  child: DiagnosticsPage(
                    bridge: widget.bridge,
                    machineId: widget.machineId,
                    initialBundle: _bundle,
                  ),
                ),
              ),
              child: const Text('Details'),
            ),
            OutlinedButton(
              onPressed: widget.machineId == null || _busy ? null : _check,
              child: const Text('Run check'),
            ),
          ],
        ),
        child: PhoneSettingsCard(
          children: [
            PhoneSettingsEmpty(
              version ?? "Run a check to see the server's health",
            ),
          ],
        ),
      );
    }
    return PhoneSettingsDetail(
      title: 'Diagnostics',
      referenceStyle: true,
      surfaceColor: focusSettingsBackground(context),
      children: [
        Align(
          alignment: Alignment.centerLeft,
          child: OutlinedButton(
            onPressed: widget.machineId == null || _busy ? null : _check,
            child: const Text('Refresh'),
          ),
        ),
        const SizedBox(height: 12),
        if (bundle == null)
          Text('No diagnostics yet.', style: muted)
        else ...[
          Text(version!, style: muted),
          for (final check in bundle['checks'] as List<dynamic>)
            if (_checkName(check['name']) case final name?) ...[
              const SizedBox(height: 12),
              Text(
                [name, _checkState(check['state'])].nonNulls.join(' · '),
                style: const TextStyle(fontSize: 13),
              ),
            ],
          if ((bundle['events'] as List<dynamic>).isNotEmpty) ...[
            const SizedBox(height: 20),
            PhoneSettingsSection(
              title: 'Activity',
              referenceStyle: true,
              titleSize: 13,
              bottomSpacing: 0,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  for (final event in bundle['events'] as List<dynamic>)
                    Text(
                      [
                        _timestamp(context, event['at']),
                        _eventName(event['operation']),
                        _eventState(event['outcome']),
                      ].nonNulls.join(' · '),
                      style: muted,
                    ),
                ],
              ),
            ),
            const SizedBox(height: 12),
          ],
          Align(
            alignment: Alignment.centerLeft,
            child: OutlinedButton(
              onPressed: () => _copy(bundle),
              child: const Text('Copy report'),
            ),
          ),
        ],
      ],
    );
  }
}
