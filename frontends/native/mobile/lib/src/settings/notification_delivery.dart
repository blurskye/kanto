import 'dart:async';
import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../bridge.dart';
import '../rust/api.dart' as api;
import 'phone_preferences.dart';

const defaultNotifications = api.PhoneNotifications(
  completion: false,
  botAsk: true,
  question: false,
  failure: false,
  quota: false,
  schedule: false,
  resetExpiry: false,
  sound: false,
);

const notificationLabels = {
  'completion': 'Run finished',
  'bot_ask': 'A bot needs your OK',
  'question': 'Agent has a question',
  'failure': 'Run failed',
  'low_quota': 'Quota low',
  'exhausted_quota': 'Quota low',
  'schedule': 'Scheduled prompt results',
  'reset_expiry': 'Expiring reset benefits',
};

bool notificationEnabled(api.PhoneNotifications value, String kind) =>
    switch (kind) {
      'completion' => value.completion,
      'bot_ask' => value.botAsk,
      'question' => value.question,
      'failure' => value.failure,
      'low_quota' || 'exhausted_quota' => value.quota,
      'schedule' => value.schedule,
      'reset_expiry' => value.resetExpiry,
      'sound' => value.sound,
      'quiet' => value.quietStart != null,
      _ => false,
    };

api.PhoneNotifications changeNotification(
  api.PhoneNotifications value,
  String kind,
  bool enabled, {
  int? start,
  int? end,
}) => api.PhoneNotifications(
  completion: kind == 'completion' ? enabled : value.completion,
  botAsk: kind == 'bot_ask' ? enabled : value.botAsk,
  question: kind == 'question' ? enabled : value.question,
  failure: kind == 'failure' ? enabled : value.failure,
  quota: kind == 'low_quota' ? enabled : value.quota,
  schedule: kind == 'schedule' ? enabled : value.schedule,
  resetExpiry: kind == 'reset_expiry' ? enabled : value.resetExpiry,
  sound: kind == 'sound' ? enabled : value.sound,
  quietStart: kind == 'quiet'
      ? (enabled ? start ?? 1320 : null)
      : value.quietStart,
  quietEnd: kind == 'quiet' ? (enabled ? end ?? 420 : null) : value.quietEnd,
);

bool quietNow(api.PhoneNotifications value, DateTime now) {
  final start = value.quietStart;
  final end = value.quietEnd;
  if (start == null || end == null) return false;
  final minute = now.hour * 60 + now.minute;
  return start < end
      ? minute >= start && minute < end
      : minute >= start || minute < end;
}

enum NotificationLink { connecting, connected, reconnecting, ended }

class _MachineDelivery {
  _MachineDelivery(this.machine);
  api.MachineSummary machine;
  StreamSubscription<api.MachineUpdate>? subscription;
  NotificationLink link = NotificationLink.connecting;
  Future<bool>? reading;
  bool pending = false;
  bool baseline = false;
}

/// One app-wide reader. A push wakes only the machine that changed.
class NotificationDelivery extends ChangeNotifier {
  NotificationDelivery(this.bridge, this.preferences);
  final KantoBridge bridge;
  final PhonePreferences preferences;
  static const channel = MethodChannel('bot.kanto.flutter/notifications');
  String permission = 'unavailable';
  Timer? _permissionRetry;
  int _permissionRead = 0;
  bool _disposed = false;
  final Map<String, BigInt> _cursors = {};
  final Map<String, _MachineDelivery> _machines = {};

  NotificationLink? linkFor(String machineId) => _machines[machineId]?.link;

  Future<void> start() => refreshPermission();

  void updateMachines(List<api.MachineSummary> machines) {
    if (_disposed) return;
    final ids = machines.map((machine) => machine.id).toSet();
    for (final id in _machines.keys.toList()) {
      if (ids.contains(id)) continue;
      unawaited(_machines.remove(id)!.subscription?.cancel());
      _cursors.remove(id);
    }
    for (final machine in machines) {
      final watch = _machines[machine.id];
      if (watch == null) {
        _open(machine);
      } else {
        watch.machine = machine;
      }
    }
  }

  _MachineDelivery _open(api.MachineSummary machine, {bool baseline = false}) {
    final watch = _MachineDelivery(machine)..baseline = baseline;
    _machines[machine.id] = watch;
    watch.subscription = bridge.watchNotificationMachine(machine.id).listen(
      (update) {
        if (!_current(watch)) return;
        switch (update) {
          case api.MachineUpdate_Reconnecting():
            _link(watch, NotificationLink.reconnecting);
          case api.MachineUpdate_Ended():
            _link(watch, NotificationLink.ended);
          case api.MachineUpdate_DataChanged(:final machineId, :final domain)
              when machineId == machine.id &&
                  (domain == api.PhoneChangeDomain.all ||
                      domain == api.PhoneChangeDomain.notifications):
            _link(watch, NotificationLink.connected);
            unawaited(_wake(watch));
          default:
            break;
        }
      },
      onError: (Object _) => _link(watch, NotificationLink.reconnecting),
      onDone: () => _link(watch, NotificationLink.ended),
    );
    return watch;
  }

  bool _current(_MachineDelivery watch) =>
      !_disposed && identical(_machines[watch.machine.id], watch);

  void _link(_MachineDelivery watch, NotificationLink link) {
    if (!_current(watch) || watch.link == link) return;
    watch.link = link;
    notifyListeners();
  }

  /// Replaces just this reader, leaving other machines and subscribers alone.
  /// Establishes a fresh baseline rather than showing older notices.
  Future<bool> reconnect(String machineId) async {
    final old = _machines[machineId];
    if (_disposed || old == null) return false;
    unawaited(old.subscription?.cancel());
    final watch = _open(old.machine, baseline: true);
    notifyListeners();
    return _wake(watch);
  }

  Future<void> refreshPermission() {
    _permissionRetry?.cancel();
    return _readPermission(++_permissionRead, 1);
  }

  Future<void> _readPermission(int read, int delay) async {
    if (_disposed || read != _permissionRead) return;
    try {
      final result = await channel.invokeMethod<String>('permission');
      _setPermission(read, result);
    } on MissingPluginException {
      // Optional on some devices. Leave any last-known permission in place.
    } catch (_) {
      if (_disposed || read != _permissionRead) return;
      _permissionRetry = Timer(Duration(seconds: delay), () {
        _readPermission(read, delay < 16 ? delay * 2 : delay);
      });
    }
  }

  void _setPermission(int read, String? result) {
    if (_disposed || read != _permissionRead || result == null) return;
    if (permission == result) return;
    permission = result;
    if (result == 'granted') {
      for (final watch in _machines.values) {
        watch.baseline = true;
        if (watch.link == NotificationLink.connected) unawaited(_wake(watch));
      }
    }
    notifyListeners();
  }

  Future<bool> requestPermission() async {
    _permissionRetry?.cancel();
    final read = ++_permissionRead;
    try {
      _setPermission(read, await channel.invokeMethod<String>('request'));
      return true;
    } catch (_) {
      if (!_disposed && read == _permissionRead) unawaited(refreshPermission());
      return false;
    }
  }

  Future<bool> openSettings() async {
    try {
      await channel.invokeMethod<void>('settings');
    } catch (_) {
      return false;
    }
    unawaited(refreshPermission());
    return true;
  }

  Future<bool> _wake(_MachineDelivery watch) {
    if (!_current(watch) || permission != 'granted') {
      return Future.value(false);
    }
    watch.pending = true;
    return watch.reading ??= _drain(watch).whenComplete(() => watch.reading = null);
  }

  Future<bool> _drain(_MachineDelivery watch) async {
    final machine = watch.machine;
    bool ok = false;
    while (watch.pending && _current(watch) && permission == 'granted') {
      watch.pending = false;
      try {
        bool more;
        do {
          final after = watch.baseline ? null : _cursors[machine.id];
          final page =
              jsonDecode(await bridge.notificationPage(machine.id, after))
                  as Map<String, dynamic>;
          if (!_current(watch) || permission != 'granted') return false;
          // Null cursors are baseline-only. The bridge checks machine and page identity.
          watch.baseline = false;
          if (after != null) {
            for (final event in page['events'] as List) {
              final cursor = BigInt.parse('${event['cursor']}');
              final value =
                  preferences.value?.notifications ?? defaultNotifications;
              final kind = event['kind'] as String;
              if (notificationEnabled(value, kind) &&
                  !quietNow(value, DateTime.now())) {
                await channel.invokeMethod<void>('show', {
                  'id': '${machine.id}:${event['event_id']}',
                  'title': notificationLabels[kind] ?? 'Kanto',
                  'body': machine.label,
                  'sound': value.sound,
                });
                if (!_current(watch) || permission != 'granted') return false;
              }
              _cursors[machine.id] = cursor;
            }
          }
          _cursors[machine.id] = BigInt.parse('${page['next']}');
          more = page['more'] == true;
        } while (more);
        ok = true;
      } catch (_) {
        // Leave the last acknowledged cursor in place. A push or explicit
        // recovery can re-read it without showing background failure text.
        ok = false;
      }
    }
    return ok;
  }

  @override
  void dispose() {
    _disposed = true;
    for (final watch in _machines.values) {
      unawaited(watch.subscription?.cancel());
    }
    _machines.clear();
    _permissionRetry?.cancel();
    super.dispose();
  }
}

class NotificationDeliveryScope
    extends InheritedNotifier<NotificationDelivery> {
  const NotificationDeliveryScope({
    super.key,
    required NotificationDelivery delivery,
    required super.child,
  }) : super(notifier: delivery);
  static NotificationDelivery? maybeOf(BuildContext context) => context
      .dependOnInheritedWidgetOfExactType<NotificationDeliveryScope>()
      ?.notifier;
}
