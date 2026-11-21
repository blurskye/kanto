import 'package:flutter/material.dart';

import 'focus_settings_dialog.dart' show focusSettingsBackground;

import '../bridge.dart';
import '../color_tokens.dart';
import '../rust/api.dart' as api;
import 'phone_preferences.dart';
import 'phone_settings_detail.dart';
import 'settings_widgets.dart';
import 'phone_settings_shell.dart';
import 'schedule_create_page.dart';

/// Machine-owned schedules, created and controlled through the daemon.
class SchedulesPage extends StatefulWidget {
  const SchedulesPage({
    super.key,
    required this.bridge,
    required this.machineId,
  });

  final KantoBridge bridge;

  /// The machine whose schedules are shown, or null when none is chosen.
  final String? machineId;

  @override
  State<SchedulesPage> createState() => _SchedulesPageState();
}

class _SchedulesPageState extends State<SchedulesPage> {
  final _schedules = SettingsRead<List<api.ScheduleRow>>();
  final _feedback = PhoneSettingsFeedback();
  int _resource = 0;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    _reload();
  }

  @override
  void didUpdateWidget(SchedulesPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _resource++;
      _busy = false;
      _feedback.clear();
      _schedules.cancel(clear: true);
      _reload();
    }
  }

  @override
  void dispose() {
    _feedback.clear();
    _schedules.cancel();
    super.dispose();
  }

  void _reload() {
    final machineId = widget.machineId;
    final bridge = widget.bridge;
    if (machineId == null) return;
    _schedules.load(
      () => bridge.schedulesList(machineId),
      () => setState(() {}),
    );
  }

  Future<void> _change(
    Future<void> Function() action,
    String failureMessage,
  ) async {
    if (_busy) return;
    final resource = _resource;
    final finish = _feedback.begin(context);
    setState(() => _busy = true);
    try {
      await action();
    } catch (_) {
      finish(failureMessage);
      return;
    } finally {
      if (mounted && resource == _resource) {
        setState(() => _busy = false);
      }
    }
    if (mounted && resource == _resource) _reload();
  }

  Future<void> _remove(api.ScheduleRow row) async {
    final machineId = widget.machineId;
    if (machineId == null || _busy) return;
    final resource = _resource;
    _feedback.clear();
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Remove ${row.name}?'),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(true),
            child: const Text('Remove'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted || resource != _resource) return;
    await _change(
      () => widget.bridge.removeSchedule(
        machineId: machineId,
        id: row.id,
        revision: row.revision,
      ),
      "Couldn't remove the schedule. Try again.",
    );
  }

  @override
  Widget build(BuildContext context) {
    final schedules = _schedules.value;
    return Scaffold(
      backgroundColor: focusSettingsBackground(context),
      appBar: const PhoneSettingsHeader(title: 'Schedules'),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.fromLTRB(11, 14, 11, 24),
          children: [
            if (widget.machineId == null)
              const SettingsNote('No machine is chosen.')
            else ...[
              Wrap(
                spacing: 8,
                children: [
                  OutlinedButton(
                    onPressed: () async {
                      _feedback.clear();
                      final machineId = widget.machineId!;
                      final bridge = widget.bridge;
                      final resource = _resource;
                      final saved = await Navigator.of(context).push<bool>(
                        MaterialPageRoute(
                          builder: (_) => ScheduleCreatePage(
                            bridge: bridge,
                            machineId: machineId,
                          ),
                        ),
                      );
                      if (saved == true && mounted && resource == _resource) {
                        _reload();
                      }
                    },
                    child: const Text('New schedule'),
                  ),
                  OutlinedButton(
                    onPressed: _reload,
                    child: const Text('Refresh activity'),
                  ),
                ],
              ),
              const SizedBox(height: 16),
              if (schedules != null)
                if (schedules.isEmpty)
                  const Text(
                    'No schedules yet.',
                    style: TextStyle(fontSize: 13),
                  )
                else
                  for (final row in schedules)
                    _ScheduleTile(
                      row: row,
                      onTogglePaused: _busy
                          ? null
                          : () => _change(
                              () => widget.bridge.setSchedulePaused(
                                machineId: widget.machineId!,
                                id: row.id,
                                revision: row.revision,
                                paused: !row.paused,
                              ),
                              row.paused
                                  ? "Couldn't resume the schedule. Try again."
                                  : "Couldn't pause the schedule. Try again.",
                            ),
                      onRemove: _busy ? null : () => _remove(row),
                    ),
            ],
          ],
        ),
      ),
    );
  }
}

/// One schedule: its name, its state, when it next runs, and what can be done to it.
class _ScheduleTile extends StatelessWidget {
  const _ScheduleTile({
    required this.row,
    required this.onTogglePaused,
    required this.onRemove,
  });

  final api.ScheduleRow row;
  final VoidCallback? onTogglePaused;
  final VoidCallback? onRemove;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final next = row.nextAt;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  row.name,
                  style: TextStyle(color: colors.textPrimary, fontSize: 15.2),
                ),
              ),
              IconButton(
                tooltip: 'Remove ${row.name}',
                onPressed: onRemove,
                icon: const Icon(Icons.delete_outline),
              ),
            ],
          ),
          Text(
            row.paused ? 'Paused' : 'Scheduled',
            style: TextStyle(color: colors.textMuted, fontSize: 13),
          ),
          if (next != null)
            Text(
              'Next: ${_when(next)}',
              style: TextStyle(color: colors.textMuted, fontSize: 13),
            ),
          if (!row.paused || row.supportReason == null)
            Align(
              alignment: Alignment.centerLeft,
              child: OutlinedButton(
                onPressed: onTogglePaused,
                child: Text(row.paused ? 'Resume' : 'Pause'),
              ),
            ),
        ],
      ),
    );
  }
}

/// A moment in seconds since the Unix epoch, in local time.
String _when(int seconds) {
  final time = DateTime.fromMillisecondsSinceEpoch(seconds * 1000).toLocal();
  String two(int value) => value.toString().padLeft(2, '0');
  return '${time.year}-${two(time.month)}-${two(time.day)} '
      '${two(time.hour)}:${two(time.minute)}';
}
