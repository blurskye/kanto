import 'dart:async';

import 'package:flutter/material.dart';

import 'bridge.dart';
import 'chat/pending_sends.dart';
import 'chats/chats_screen.dart';
import 'pairing/pairing_screen.dart';
import 'rust/api.dart' as api;
import 'settings/phone_preferences.dart';
import 'settings/notification_delivery.dart';
import 'theme.dart';
import 'color_tokens.dart';

class KantoApp extends StatefulWidget {
  const KantoApp({super.key, required this.bridge});

  final KantoBridge bridge;

  @override
  State<KantoApp> createState() => _KantoAppState();
}

class _KantoAppState extends State<KantoApp> {
  Timer? _retry;
  int _retryMilliseconds = 500;

  late final PhonePreferences _preferences = PhonePreferences(widget.bridge);

  late final NotificationDelivery _notifications = NotificationDelivery(
    widget.bridge,
    _preferences,
  );

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    if (!mounted) return;
    try {
      await widget.bridge.initialize();
    } catch (_) {
      if (!mounted) return;
      _retry = Timer(Duration(milliseconds: _retryMilliseconds), _load);
      if (_retryMilliseconds < 4000) _retryMilliseconds *= 2;
      return;
    }
    if (!mounted) return;
    await _preferences.load();
    if (mounted) await _notifications.start();
  }

  @override
  void dispose() {
    _retry?.cancel();
    _notifications.dispose();
    _preferences.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return PhonePreferencesScope(
      preferences: _preferences,
      child: NotificationDeliveryScope(
        delivery: _notifications,
        child: ListenableBuilder(
          listenable: _preferences,
          builder: (context, _) {
            final value = _preferences.value;
            return MaterialApp(
              title: 'Kanto',
              debugShowCheckedModeBanner: false,
              theme: kantoTheme(
                Brightness.light,
                appearance: KantoColors.forAppearance(
                  false,
                  palette: value?.themeLight,
                  accent: value?.accent,
                  diff: value?.diffColors,
                ),
                compact: value?.compact ?? false,
              ),
              darkTheme: kantoTheme(
                Brightness.dark,
                appearance: KantoColors.forAppearance(
                  true,
                  palette: value?.themeDark,
                  accent: value?.accent,
                  diff: value?.diffColors,
                ),
                compact: value?.compact ?? false,
              ),
              themeMode: _themeMode(value?.theme),
              builder: (context, child) => MediaQuery(
                data: MediaQuery.of(context).copyWith(
                  textScaler: TextScaler.linear((value?.scale ?? 100) / 100),
                ),
                child: child ?? const SizedBox.shrink(),
              ),
              home: Startup(bridge: widget.bridge),
            );
          },
        ),
      ),
    );
  }
}

ThemeMode _themeMode(api.PhoneTheme? theme) => switch (theme) {
  api.PhoneTheme.light => ThemeMode.light,
  api.PhoneTheme.dark => ThemeMode.dark,
  _ => ThemeMode.system,
};

/// Opens on the saved runtime, or on pairing when none is saved.
class Startup extends StatefulWidget {
  const Startup({super.key, required this.bridge});

  final KantoBridge bridge;

  @override
  State<Startup> createState() => _StartupState();
}

class _StartupState extends State<Startup> {
  /// Unconfirmed sends live for the app, so a reopened chat still finds them.
  final PendingSends _pendingSends = PendingSends();
  final Completer<bool> _paired = Completer<bool>();
  Timer? _retry;
  int _retryMilliseconds = 500;
  bool _hasMachine = false;

  @override
  void initState() {
    super.initState();
    _check();
  }

  Future<void> _check() async {
    if (!mounted) return;
    try {
      await widget.bridge.initialize();
      if (!mounted) return;
      final machines = await widget.bridge.pairedMachines();
      if (mounted) _paired.complete(machines.isNotEmpty);
    } catch (_) {
      if (!mounted) return;
      _retry = Timer(Duration(milliseconds: _retryMilliseconds), _check);
      if (_retryMilliseconds < 4000) _retryMilliseconds *= 2;
    }
  }

  @override
  void dispose() {
    _retry?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return FutureBuilder<bool>(
      future: _paired.future,
      builder: (context, snapshot) {
        if (!snapshot.hasData) {
          return const Scaffold(
            body: Center(child: CircularProgressIndicator(strokeWidth: 2)),
          );
        }
        if (_hasMachine || snapshot.data == true) {
          return ChatsScreen(
            bridge: widget.bridge,
            pendingSends: _pendingSends,
          );
        }
        return PairingScreen(
          bridge: widget.bridge,
          onPaired: (api.MachineSummary machine) =>
              setState(() => _hasMachine = true),
        );
      },
    );
  }
}
