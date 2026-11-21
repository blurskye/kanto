import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/pairing/pairing_screen.dart';
import 'package:kanto/src/settings/general_profile_page.dart';
import 'package:kanto/src/settings/phone_preferences.dart';
import 'package:kanto/src/settings/settings_widgets.dart';

import 'support/fake_bridge.dart';

Future<void> pumpPage(
  WidgetTester tester,
  FakeBridge bridge, {
  String? machineId = 'machine-a',
  VoidCallback? onOpenConnectedMachines,
}) async {
  final preferences = PhonePreferences(bridge);
  await preferences.load();
  await tester.pumpWidget(
    MaterialApp(
      home: PhonePreferencesScope(
        preferences: preferences,
        child: GeneralProfilePage(
          bridge: bridge,
          machineId: machineId,
          onOpenConnectedMachines: onOpenConnectedMachines ?? () {},
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
  await tester.tap(find.text('More settings'));
  await tester.pumpAndSettle();
}

/// The visibility rows sit below the fold, and the list builds them as they scroll in.
Future<void> scrollTo(WidgetTester tester, Finder finder) async {
  await tester.drag(find.byType(ListView), const Offset(0, 2000));
  await tester.pumpAndSettle();
  await tester.scrollUntilVisible(
    finder,
    150,
    scrollable: find
        .descendant(
          of: find.byType(ListView),
          matching: find.byType(Scrollable),
        )
        .first,
  );
  await tester.pumpAndSettle();
}

class _GeneralReadBridge extends FakeBridge {
  _GeneralReadBridge({super.machines});

  bool rejectAddress = false;

  @override
  Future<api.DiagnosticsView> diagnostics(String machineId) async {
    if (rejectAddress) throw StateError('private address detail');
    return super.diagnostics(machineId);
  }
}

void main() {
  testWidgets('General opens the real machine pairing route', (tester) async {
    final bridge = FakeBridge();
    await pumpPage(tester, bridge);
    await tester.tap(find.text('Add remote machine'));
    await tester.pumpAndSettle();
    expect(find.byType(PairingScreen), findsOneWidget);
    expect(
      tester.widget<PairingScreen>(find.byType(PairingScreen)).bridge,
      same(bridge),
    );
  });

  testWidgets('Connected machines still opens from More settings', (
    tester,
  ) async {
    var opened = false;
    await pumpPage(
      tester,
      FakeBridge(),
      onOpenConnectedMachines: () => opened = true,
    );
    await scrollTo(tester, find.text('Connected machines'));
    await tester.tap(find.text('Connected machines'));
    expect(opened, isTrue);
  });

  testWidgets('shows the phone name, the account and the visibility switches', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..deviceProfileValue = api.DeviceProfileInfo(name: 'Pixel 8', pending: 0)
      ..accountValue = api.AccountStatus(username: 'owner', hasPassword: true);
    await pumpPage(tester, bridge);

    await scrollTo(tester, find.text('Pixel 8'));
    expect(find.text('Pixel 8'), findsOneWidget);
    await scrollTo(tester, find.text('owner'));
    expect(find.text('owner'), findsOneWidget);
    expect(find.text('Change password'), findsOneWidget);
    await scrollTo(tester, find.text('Show stats'));
    expect(find.text('Show stats'), findsOneWidget);
    await scrollTo(tester, find.text('Developer mode'));
    expect(find.text('Developer mode'), findsOneWidget);
  });

  testWidgets('a visibility switch saves the setting on this phone', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pumpPage(tester, bridge);

    final contextSwitch = find.descendant(
      of: find.widgetWithText(SettingsSwitchRow, 'Context sent to the model'),
      matching: find.byType(Switch),
    );
    await scrollTo(tester, contextSwitch);
    await tester.tap(contextSwitch);
    await tester.pumpAndSettle();

    expect(bridge.devicePreferencesSaves.single.showContextInjection, isTrue);
    expect(tester.widget<Switch>(contextSwitch).value, isTrue);
  });

  testWidgets('a setting the phone cannot save goes back to its old value', (
    tester,
  ) async {
    final bridge = FakeBridge()..devicePreferencesSaveFails = true;
    await pumpPage(tester, bridge);

    await scrollTo(tester, find.text('Developer mode'));
    await tester.tap(find.byType(Switch).last);
    await tester.pumpAndSettle();

    expect(tester.widget<Switch>(find.byType(Switch).last).value, isFalse);
    expect(find.byType(PhoneSettingsToast), findsOneWidget);
    expect(find.text("Couldn't save. Try again."), findsOneWidget);
  });

  testWidgets('renaming the phone saves the new name', (tester) async {
    final bridge = FakeBridge()
      ..deviceProfileValue = api.DeviceProfileInfo(name: 'Pixel 8', pending: 0);
    await pumpPage(tester, bridge);

    await scrollTo(tester, find.text('Pixel 8'));
    await tester.tap(find.text('Pixel 8'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'Work phone');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();

    expect(bridge.deviceNameSaves, ['Work phone']);
    expect(find.text('Work phone'), findsOneWidget);
  });

  testWidgets('a new owner password is saved and the page says so', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..accountValue = api.AccountStatus(username: 'owner', hasPassword: false);
    await pumpPage(tester, bridge);

    await scrollTo(tester, find.text('Set password'));
    await tester.tap(find.widgetWithText(OutlinedButton, 'Set password'));
    await tester.pumpAndSettle();
    expect(find.widgetWithText(TextField, 'Current password'), findsNothing);
    await tester.enterText(
      find.widgetWithText(TextField, 'New password'),
      'correct horse battery',
    );
    await tester.enterText(
      find.widgetWithText(TextField, 'Repeat new password'),
      'correct horse battery',
    );
    await tester.ensureVisible(
      find.widgetWithText(FilledButton, 'Save password'),
    );
    await tester.tap(find.widgetWithText(FilledButton, 'Save password'));
    await tester.pumpAndSettle();

    expect(bridge.ownerPasswordSaves.single.machineId, 'machine-a');
    expect(bridge.ownerPasswordSaves.single.currentPassword, isNull);
    expect(bridge.ownerPasswordSaves.single.password, 'correct horse battery');
    expect(find.text('Password saved.'), findsOneWidget);
  });

  testWidgets(
    'a rejected password save keeps the form and clears feedback on edit',
    (tester) async {
      final bridge = FakeBridge()
        ..accountValue = api.AccountStatus(username: 'owner', hasPassword: true)
        ..ownerPasswordError =
            'The current password is incorrect, or the session has ended.';
      await pumpPage(tester, bridge);

      await scrollTo(tester, find.text('Change password'));
      await tester.tap(find.widgetWithText(OutlinedButton, 'Change password'));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.widgetWithText(TextField, 'Current password'),
        'wrong password',
      );
      await tester.enterText(
        find.widgetWithText(TextField, 'New password'),
        'correct horse battery',
      );
      await tester.enterText(
        find.widgetWithText(TextField, 'Repeat new password'),
        'correct horse battery',
      );
      await tester.ensureVisible(
        find.widgetWithText(FilledButton, 'Save password'),
      );
      await tester.tap(find.widgetWithText(FilledButton, 'Save password'));
      await tester.pumpAndSettle();

      expect(bridge.ownerPasswordSaves, isEmpty);
      final repeat = find.widgetWithText(TextField, 'Repeat new password');
      expect(
        tester.widget<TextField>(repeat).controller!.text,
        'correct horse battery',
      );
      expect(
        find.textContaining('The current password is incorrect'),
        findsNothing,
      );
      expect(
        find.text("Couldn't save the password. Try again."),
        findsOneWidget,
      );
      await tester.enterText(repeat, 'updated password');
      await tester.pump();
      expect(find.text("Couldn't save the password. Try again."), findsNothing);
    },
  );

  testWidgets('General retains machines, address and account on read failure', (
    tester,
  ) async {
    api.DiagnosticsView address(String address) => api.DiagnosticsView(
      signedInAs: null,
      runtimeId: '',
      endpointId: '',
      address: address,
      protocolVersion: 0,
    );
    final bridge =
        _GeneralReadBridge(
            machines: [
              api.MachineSummary(
                id: 'machine-a',
                label: 'Desk',
                isDefault: true,
              ),
            ],
          )
          ..accountValue = api.AccountStatus(
            username: 'Casey',
            hasPassword: true,
          )
          ..deviceProfileValue = api.DeviceProfileInfo(
            name: 'Work phone',
            pending: 1,
          )
          ..diagnosticsValue = address('First address');
    await pumpPage(tester, bridge);
    await tester.tap(find.text('Address'));
    await tester.pumpAndSettle();
    expect(find.text('First address', findRichText: true), findsOneWidget);
    await tester.tap(find.text('Address'));
    await tester.pumpAndSettle();
    bridge.rejectAddress = true;
    await tester.tap(find.text('Address'));
    await tester.pump();
    expect(find.text('First address', findRichText: true), findsOneWidget);
    expect(find.textContaining('private address detail'), findsNothing);
    bridge.rejectAddress = false;
    bridge.diagnosticsValue = address('New address');
    await tester.pump(const Duration(seconds: 1));
    await tester.pump();
    expect(find.text('New address', findRichText: true), findsOneWidget);

    await tester.tap(find.text('Add remote machine'));
    await tester.pumpAndSettle();
    bridge.failPairedReads = 1;
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.text('Desk'), findsOneWidget);
    expect(find.textContaining('paired read detail'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    expect(bridge.pairedReads, 3);

    await scrollTo(tester, find.text('Change password'));
    bridge.accountError = 'private account detail';
    await tester.tap(find.text('Change password'));
    await tester.pumpAndSettle();
    expect(find.text('Casey'), findsOneWidget);
    expect(find.textContaining('private account detail'), findsNothing);
    expect(find.textContaining('Syncing'), findsNothing);
    bridge.accountError = null;
    bridge.accountValue = api.AccountStatus(
      username: 'Jamie',
      hasPassword: true,
    );
    await tester.pump(const Duration(seconds: 1));
    await tester.pump();
    expect(find.text('Jamie'), findsOneWidget);
  });

  testWidgets(
    'without a chosen machine the account and password are unavailable',
    (tester) async {
      final bridge = FakeBridge()
        ..accountValue = api.AccountStatus(
          username: 'owner',
          hasPassword: false,
        );
      await pumpPage(tester, bridge, machineId: null);

      await scrollTo(tester, find.text('Set password'));
      expect(find.text('Signed in as'), findsNothing);
      expect(find.text('owner'), findsNothing);
      final button = tester.widget<OutlinedButton>(
        find.widgetWithText(OutlinedButton, 'Set password'),
      );
      expect(button.onPressed, isNull);
    },
  );
}
