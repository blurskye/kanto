import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/settings/about_page.dart';
import 'package:kanto/src/settings/diagnostics_page.dart';
import 'package:kanto/src/settings/settings_widgets.dart';
import 'package:kanto/src/settings/settings_form_dialog.dart';

import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';
import 'support/golden_fonts.dart';

Future<void> pump(WidgetTester tester, Widget page) async {
  await tester.pumpWidget(
    MaterialApp(
      theme: autoUpdateGoldenFiles ? kantoTheme(Brightness.dark) : null,
      debugShowCheckedModeBanner: !autoUpdateGoldenFiles,
      home: page,
    ),
  );
  await tester.pumpAndSettle();
}

class _RecoveringAboutBridge extends FakeBridge {
  int metadataReads = 0;
  int licenceReads = 0;

  @override
  Future<String> updateSettings(String machineId) async {
    if (++metadataReads == 1) throw StateError('private metadata failure');
    return super.updateSettings(machineId);
  }

  @override
  Future<String> serverLicences(String machineId) async {
    if (++licenceReads == 1) throw StateError('private licence read');
    if (licenceReads == 2) return super.serverLicences(machineId);
    return '{"complete":true,"notices":[{"package":"Test package","version":"1","expression":"MIT","notice":"Exact notice Ω\\r\\n"},{"package":"Recovered","version":"2","expression":"MIT","notice":"Exact second notice"}]}';
  }
}

void main() {
  if (autoUpdateGoldenFiles) setUpAll(loadPhoneFonts);
  testWidgets('diagnostics fetches only the safe bundle on request', (
    tester,
  ) async {
    if (autoUpdateGoldenFiles) {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
    }
    final bridge = FakeBridge();
    final bundle =
        jsonDecode(bridge.diagnosticsBundleValue) as Map<String, dynamic>;
    bundle['observed_at'] = 1793664000;
    bundle['checks'].add({'name': 'private_check', 'state': 'ok'});
    bundle['events'].add({
      'at': 1793664000,
      'operation': 'private_operation',
      'outcome': 'failed',
    });
    bridge.diagnosticsBundleValue = jsonEncode(bundle);
    Object? copied;
    final messenger = tester.binding.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      if (call.method == 'Clipboard.setData') copied = call.arguments['text'];
      return null;
    });
    addTearDown(
      () => messenger.setMockMethodCallHandler(SystemChannels.platform, null),
    );
    await pump(tester, DiagnosticsPage(bridge: bridge, machineId: 'desk'));

    expect(bridge.diagnosticsBundleCalls, 0);
    expect(find.text('No diagnostics yet.'), findsOneWidget);
    await tester.tap(find.text('Refresh'));
    await tester.pumpAndSettle();
    expect(bridge.diagnosticsBundleCalls, 1);
    expect(bridge.diagnosticsCalls, 0);
    expect(find.text('Storage · Done'), findsOneWidget);
    final context = tester.element(find.byType(DiagnosticsPage));
    final l10n = MaterialLocalizations.of(context);
    final local = DateTime.fromMillisecondsSinceEpoch(1793664000000);
    final when =
        '${l10n.formatShortDate(local)}, '
        '${l10n.formatTimeOfDay(TimeOfDay.fromDateTime(local))}';
    expect(find.text('Version 0.1.0 · checked $when'), findsOneWidget);
    expect(find.text('$when · Activity · Failed'), findsOneWidget);
    for (final raw in [
      'SQLite is available',
      'Messages are left out',
      'private_',
      'Protected backups are not available',
    ]) {
      expect(find.textContaining(raw), findsNothing);
    }
    if (autoUpdateGoldenFiles) {
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/capture_diagnostics.png'),
      );
    }
    await tester.tap(find.text('Copy report'));
    await tester.pump();
    expect(jsonDecode(copied as String), bundle);
  });

  testWidgets('a rejected refresh retains the report and shows one toast', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pump(tester, DiagnosticsPage(bridge: bridge, machineId: 'desk'));
    expect(bridge.diagnosticsBundleCalls, 0);
    await tester.tap(find.text('Refresh'));
    await tester.pumpAndSettle();
    bridge.diagnosticsBundleValue = 'private diagnostic failure';
    await tester.tap(find.text('Refresh'));
    await tester.pumpAndSettle();
    expect(bridge.diagnosticsBundleCalls, 2);
    expect(find.text('Storage · Done'), findsOneWidget);
    expect(find.text("Couldn't check. Try again."), findsOneWidget);
    expect(find.textContaining('private diagnostic failure'), findsNothing);
  });

  testWidgets('a background read silently recovers the installed version', (
    tester,
  ) async {
    final bridge = _RecoveringAboutBridge();
    await pump(tester, AboutUpdatesPage(bridge: bridge, machineId: 'desk'));
    expect(find.textContaining('private metadata failure'), findsNothing);
    expect(find.text("Couldn't check."), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(bridge.metadataReads, 2);
    expect(find.text('Version 0.1.0'), findsOneWidget);
    expect(find.text('No update for this install'), findsOneWidget);
    expect(find.text('Managed by whoever installed Kanto'), findsNothing);
    expect(find.text('0.1.0'), findsNothing);
    expect(find.text('Check for updates'), findsNothing);
    expect(find.text('Licences'), findsOneWidget);
  });

  FakeBridge updateBridge() => FakeBridge()
    ..updateSettingsValue =
        '{"runtime_id":"server-one","revision":7,"daemon":{"version":"0.1.0"},"update_support":{"state":"installation_owner","policy":"review"}}'
    ..updateCheckValue =
        '{"state":"available","checked_at":"2026-11-03","candidate":{"version":"0.1.1"},"candidate_id":"candidate-one"}';

  Future<void> review(WidgetTester tester, FakeBridge bridge) async {
    await pump(tester, AboutUpdatesPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.text('Check for updates'));
    await tester.pumpAndSettle();
    expect(bridge.updateChecks, [7]);
    await tester.tap(find.text('Review'));
    await tester.pumpAndSettle();
    expect(bridge.updatePreviews, [(7, 'candidate-one')]);
  }

  testWidgets('updates apply only the reviewed candidate and preview', (
    tester,
  ) async {
    final bridge = updateBridge()
      ..updateOutcomeValue =
          '{"state":"applied","installed":{"version":"0.1.1"}}';
    await review(tester, bridge);
    await tester.tap(find.text('Update server').last);
    await tester.pumpAndSettle();
    final request =
        jsonDecode(bridge.updateApplies.single) as Map<String, dynamic>;
    expect(request['expected_revision'], 7);
    expect(request['preview_id'], 'preview-one');
    expect(request['candidate_id'], 'candidate-one');
    expect(request['operation_id'], startsWith('phone-update-'));
    expect(find.text('Updated to 0.1.1.'), findsOneWidget);
    expect(find.text('Version 0.1.1'), findsOneWidget);
    expect(find.text('0.1.0'), findsOneWidget);
  });

  testWidgets('a blocked update uses one safe toast', (tester) async {
    if (autoUpdateGoldenFiles) {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
    }
    final bridge = updateBridge()
      ..updateOutcomeValue =
          '{"state":"blocked","reason":"private update detail"}';
    await review(tester, bridge);
    await tester.tap(find.text('Update server').last);
    await tester.pumpAndSettle();
    expect(bridge.updateApplies, hasLength(1));
    expect(find.text("Couldn't update. Try again."), findsOneWidget);
    if (autoUpdateGoldenFiles) {
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/capture_update_toast.png'),
      );
    }
    expect(find.textContaining('private update detail'), findsNothing);
    expect(find.text('Version 0.1.0'), findsOneWidget);
  });

  testWidgets('blocked preview cannot install an update', (tester) async {
    final bridge = updateBridge()
      ..updatePreviewValue =
          '{"expected_revision":7,"candidate_id":"candidate-one","preview_id":"preview-one","impact":{"explanation":"Server restarts"},"can_apply":false,"blocked_reason":"Finish unsent work first."}';
    await review(tester, bridge);
    expect(find.text('Finish unsent work first.'), findsNothing);
    expect(find.text('Server restarts'), findsNothing);
    expect(
      find.text('Server restarts; the Kanto app reconnects'),
      findsOneWidget,
    );
    expect(find.widgetWithText(FilledButton, 'Update server'), findsNothing);
    expect(bridge.updateApplies, isEmpty);
  });

  testWidgets('lost update reply is checked without repeating installation', (
    tester,
  ) async {
    final bridge = updateBridge()..updateApplyFails = true;
    await review(tester, bridge);
    await tester.tap(find.text('Update server').last);
    await tester.pumpAndSettle();
    expect(find.byType(SettingsFormDialog), findsOneWidget);
    expect(find.textContaining('Connection lost.'), findsNothing);
    expect(find.text("Couldn't save. Try again."), findsNothing);
    expect(
      tester
          .widget<FilledButton>(
            find.widgetWithText(FilledButton, 'Update server'),
          )
          .onPressed,
      isNull,
    );
    expect(bridge.updateApplies, hasLength(1));
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(find.text("The last update wasn't confirmed"), findsOneWidget);
    await tester.tap(find.text('Check'));
    await tester.pumpAndSettle();
    final request =
        jsonDecode(bridge.updateApplies.single) as Map<String, dynamic>;
    expect(bridge.updateStatusChecks, [request['operation_id']]);
    expect(bridge.updateApplies, hasLength(1));
  });

  testWidgets('embedded Diagnostics heading aligns with other headings', (
    tester,
  ) async {
    await pump(tester, AboutUpdatesPage(bridge: updateBridge(), machineId: 'desk'));
    final diagnostics = tester.getTopLeft(find.text('Diagnostics')).dx;
    expect(diagnostics, 20);
    expect(diagnostics, tester.getTopLeft(find.text('Update server')).dx);
  });

  testWidgets('licences keep real notices and quietly complete the list', (
    tester,
  ) async {
    final bridge = _RecoveringAboutBridge();
    await pump(tester, AboutUpdatesPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.text('Licences'));
    await tester.pumpAndSettle();
    expect(find.text("Couldn't check."), findsNothing);
    expect(find.textContaining('private licence read'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(
      find.descendant(
        of: find.byType(SettingsFormDialog),
        matching: find.text('Licences'),
      ),
      findsOneWidget,
    );
    expect(find.text('List may be incomplete'), findsNothing);
    await tester.tap(find.text('Test package 1 · MIT'));
    await tester.pumpAndSettle();
    expect(find.text('Exact notice Ω\r\n'), findsOneWidget);
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(bridge.licenceReads, 3);
    expect(find.text('Exact notice Ω\r\n'), findsOneWidget);
    expect(find.text('Recovered 2 · MIT'), findsOneWidget);
  });

  testWidgets('storage says it runs on the computer', (tester) async {
    await pump(
      tester,
      const SettingsUnsupportedPage(
        title: 'Storage & data',
        reason: 'Storage and cleanup run on the computer.',
      ),
    );

    expect(
      find.text('Storage and cleanup run on the computer.'),
      findsOneWidget,
    );
  });
}
