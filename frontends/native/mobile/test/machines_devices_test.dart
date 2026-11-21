import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/bridge.dart';
import 'package:kanto/src/settings/phone_preferences.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/access_devices_page.dart';
import 'package:kanto/src/settings/connected_machines_page.dart';

import 'support/fake_bridge.dart';

Future<void> pump(WidgetTester tester, Widget page) async {
  await tester.pumpWidget(MaterialApp(home: page));
  await tester.pumpAndSettle();
}

class _RejectingBridge extends FakeBridge {
  _RejectingBridge({super.machines});

  bool reject = true;
  int deviceReadFailures = 0;
  int deviceReads = 0;
  final actions = <String>[];

  @override
  Future<void> setDefaultMachine(String id) async {
    actions.add('default:$id');
    if (reject) throw StateError('private default detail');
    await super.setDefaultMachine(id);
  }

  @override
  Future<void> forgetMachine(String id) async {
    actions.add('forget:$id');
    throw StateError('private forget detail');
  }

  @override
  Future<List<api.DeviceRow>> pairedDevices(String machineId) async {
    deviceReads++;
    if (deviceReadFailures > 0) {
      deviceReadFailures--;
      throw StateError('private list detail');
    }
    return super.pairedDevices(machineId);
  }

  @override
  Future<bool> revokeDevice({
    required String machineId,
    required String deviceId,
  }) async {
    actions.add('revoke:$deviceId');
    if (reject) throw StateError('private revoke detail');
    return super.revokeDevice(machineId: machineId, deviceId: deviceId);
  }

  @override
  Future<api.PairingOfferView> createPairingOffer(String machineId) async {
    actions.add('offer:$machineId');
    if (reject) throw StateError('private offer detail');
    return super.createPairingOffer(machineId);
  }
}

class _DetailsBridge extends FakeBridge {
  final reads = <String>[];
  int deviceCount = 1;

  @override
  Future<api.MachineDetails> machineDetails(String machineId) async {
    reads.add(machineId);
    return api.MachineDetails(
      machineId: machineId,
      runtimeId: 'remote-runtime',
      machineName: 'Remote workstation',
      platform: 'linux',
      pairedDeviceCount: deviceCount,
    );
  }
}

void main() {
  test('machine details follow matching invalidations and reconnect baselines',
      () async {
    final bridge = _DetailsBridge();
    final counts = <int>[];
    final initial = Completer<void>();
    final done = bridge.watchMachineDetails('desk').forEach((details) {
      expect(details.machineId, 'desk');
      expect(details.runtimeId, 'remote-runtime');
      counts.add(details.pairedDeviceCount);
      if (!initial.isCompleted) initial.complete();
    });
    await initial.future;

    bridge.deviceCount = 2;
    bridge.machineUpdates
      ..add(const api.MachineUpdate.dataChanged(
        machineId: 'other',
        domain: api.PhoneChangeDomain.machines,
      ))
      ..add(const api.MachineUpdate.dataChanged(
        machineId: 'desk',
        domain: api.PhoneChangeDomain.accounts,
      ))
      ..add(const api.MachineUpdate.dataChanged(
        machineId: 'desk',
        domain: api.PhoneChangeDomain.machines,
      ))
      ..add(const api.MachineUpdate.dataChanged(
        machineId: 'desk',
        domain: api.PhoneChangeDomain.configuration,
      ))
      ..add(const api.MachineUpdate.reconnecting(reason: 'Disconnected'))
      ..add(const api.MachineUpdate.dataChanged(
        machineId: 'desk',
        domain: api.PhoneChangeDomain.all,
      ));
    await bridge.machineUpdates.close();
    await done;
    expect(bridge.reads, ['desk', 'desk', 'desk', 'desk']);
    expect(counts, [1, 2, 2, 2]);
  });

  testWidgets(
    'machine actions report rejection without losing the list on refresh',
    (tester) async {
      final bridge = _RejectingBridge(
        machines: [
          api.MachineSummary(
            id: 'desk',
            label: 'Desk computer',
            isDefault: false,
          ),
        ],
      );
      await pump(tester, ConnectedMachinesPage(bridge: bridge));
      Future<void> select(String label) async {
        await tester.tap(find.text('Desk computer'));
        await tester.pumpAndSettle();
        await tester.tap(find.text(label));
        await tester.pumpAndSettle();
      }

      await select('Make default');
      expect(find.text("Couldn't save. Try again."), findsOneWidget);
      expect(bridge.machines.single.isDefault, isFalse);
      await select('Forget Desk computer');
      await tester.tap(find.widgetWithText(FilledButton, 'Forget'));
      await tester.pumpAndSettle();
      expect(
        find.text("Couldn't remove the machine. Try again."),
        findsOneWidget,
      );
      expect(find.byType(PhoneSettingsToast), findsOneWidget);
      expect(find.textContaining('private'), findsNothing);
      expect(bridge.machines.single.label, 'Desk computer');

      bridge.reject = false;
      bridge.failPairedReads = 1;
      await select('Make default');
      expect(find.text('Desk computer'), findsWidgets);
      expect(find.byType(PhoneSettingsToast), findsNothing);
      expect(find.textContaining('paired read detail'), findsNothing);
      await tester.pump(const Duration(seconds: 1));
      await tester.pumpAndSettle();
      expect(bridge.pairedReads, 3);
      expect(bridge.actions, ['default:desk', 'forget:desk', 'default:desk']);
      await tester.tap(find.text('Desk computer'));
      await tester.pumpAndSettle();
      expect(find.text('Clear default'), findsOneWidget);
    },
  );

  testWidgets(
    'device actions use one toast and a failed refresh keeps the list',
    (tester) async {
      final bridge = _RejectingBridge()
        ..pairedDevicesValue = [
          api.DeviceRow(id: 'phone-1', name: 'Work phone', enabled: true),
        ];
      await pump(
        tester,
        Scaffold(
          body: AccessDevicesPage(
            bridge: bridge,
            machineId: 'desk',
            embedded: true,
          ),
        ),
      );
      Future<void> revoke() async {
        await tester.tap(find.byTooltip('Revoke Work phone'));
        await tester.pumpAndSettle();
        await tester.tap(find.widgetWithText(FilledButton, 'Revoke'));
        await tester.pumpAndSettle();
      }

      await tester.tap(find.text('Add device'));
      await tester.pumpAndSettle();
      expect(find.text("Couldn't add the device. Try again."), findsOneWidget);
      await revoke();
      expect(
        find.text("Couldn't remove the device. Try again."),
        findsOneWidget,
      );
      expect(find.byType(PhoneSettingsToast), findsOneWidget);
      expect(find.text('Work phone'), findsOneWidget);
      expect(find.textContaining('private'), findsNothing);

      bridge.reject = false;
      bridge.deviceReadFailures = 1;
      await revoke();
      expect(find.byType(PhoneSettingsToast), findsNothing);
      expect(find.text('Work phone'), findsOneWidget);
      await tester.pump(const Duration(seconds: 1));
      await tester.pumpAndSettle();
      expect(find.text('Work phone'), findsNothing);
      expect(bridge.deviceReads, 3);
      expect(bridge.actions, [
        'offer:desk',
        'revoke:phone-1',
        'revoke:phone-1',
      ]);
    },
  );

  testWidgets('machines show which one is the default', (tester) async {
    final bridge = FakeBridge(
      machines: [
        api.MachineSummary(id: 'desk', label: 'Desk computer', isDefault: true),
        api.MachineSummary(id: 'lab', label: 'Lab box', isDefault: false),
      ],
    );
    await pump(tester, ConnectedMachinesPage(bridge: bridge));

    expect(find.text('Desk computer'), findsWidgets);
    expect(find.text('Lab box'), findsWidgets);
    expect(find.text('In use'), findsOneWidget);
    await tester.tap(find.text('Desk computer'));
    await tester.pumpAndSettle();
    expect(find.text('Clear default'), findsOneWidget);
  });

  testWidgets('making a machine the default saves it', (tester) async {
    final bridge = FakeBridge(
      machines: [
        api.MachineSummary(id: 'desk', label: 'Desk computer', isDefault: true),
        api.MachineSummary(id: 'lab', label: 'Lab box', isDefault: false),
      ],
    );
    await pump(tester, ConnectedMachinesPage(bridge: bridge));

    await tester.tap(find.text('Lab box').last);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Make default'));
    await tester.pumpAndSettle();

    expect(bridge.defaultChanges.single, 'lab');
    await tester.tap(find.text('Lab box'));
    await tester.pumpAndSettle();
    expect(find.text('Clear default'), findsOneWidget);
  });

  testWidgets(
    'forgetting a machine asks first and removes it from this phone',
    (tester) async {
      final bridge = FakeBridge(
        machines: [
          api.MachineSummary(id: 'lab', label: 'Lab box', isDefault: false),
        ],
      );
      await pump(tester, ConnectedMachinesPage(bridge: bridge));

      await tester.tap(find.text('Lab box'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Forget Lab box'));
      await tester.pumpAndSettle();
      expect(find.text('Forget Lab box?'), findsOneWidget);
      await tester.tap(find.widgetWithText(FilledButton, 'Forget'));
      await tester.pumpAndSettle();

      expect(bridge.forgotten.single, 'lab');
      expect(find.text('Lab box'), findsNothing);
    },
  );

  testWidgets('access shows the paired devices and revoking one asks first', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..pairedDevicesValue = [
        api.DeviceRow(id: 'phone-1', name: 'Work phone', enabled: true),
      ];
    await pump(tester, AccessDevicesPage(bridge: bridge, machineId: 'desk'));

    expect(find.text('Work phone'), findsOneWidget);
    expect(find.text('Paired devices'), findsOneWidget);
    expect(find.text('Refresh access'), findsNothing);
    await tester.tap(find.byTooltip('Refresh'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Revoke Work phone'));
    await tester.pumpAndSettle();
    expect(find.text('Revoke Work phone?'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Revoke'));
    await tester.pumpAndSettle();

    expect(bridge.revokedDevices.single, 'phone-1');
    expect(find.text('Work phone'), findsNothing);
  });

  testWidgets('a pairing ticket is shown for another phone', (tester) async {
    final bridge = FakeBridge()
      ..pairingOfferValue = api.PairingOfferView(
        ticket: 'abc-123',
        expiresAt: 0,
      );
    await pump(tester, AccessDevicesPage(bridge: bridge, machineId: 'desk'));

    await tester.tap(find.text('Add device'));
    await tester.pumpAndSettle();

    expect(find.text('abc-123'), findsOneWidget);
  });
}
