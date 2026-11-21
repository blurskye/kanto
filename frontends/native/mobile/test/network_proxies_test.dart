import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:kanto/src/settings/phone_settings_dropdown.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/network_proxies_page.dart';
import 'package:kanto/src/settings/phone_preferences.dart';

import 'support/fake_bridge.dart';

Future<void> open(WidgetTester tester, FakeBridge bridge) async {
  tester.view.physicalSize = const Size(390, 844);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(
      home: NetworkProxiesPage(bridge: bridge, machineId: 'desk'),
    ),
  );
  await tester.pumpAndSettle();
}

Future<void> addProxy(WidgetTester tester) async {
  await tester.tap(find.text('Add proxy'));
  await tester.pumpAndSettle();
  await tester.enterText(find.byType(TextFormField).at(0), 'Office');
  await tester.enterText(
    find.byType(TextFormField).at(1),
    'https://proxy.example.com:8080',
  );
  await tester.tap(find.text('Done'));
  await tester.pumpAndSettle();
}

class _NetworkRetryBridge extends FakeBridge {
  int targetReads = 0;
  int secretReads = 0;
  bool rejectCheck = true;

  @override
  Future<String> networkTargets(String machineId) async {
    if (++targetReads == 1) throw StateError('Private target read');
    return super.networkTargets(machineId);
  }

  @override
  Future<List<api.SecretRow>> secretsList(String machineId) async {
    secretReads++;
    throw StateError('Private secret read');
  }

  @override
  Future<String> checkNetworkSettings(String machineId, int revision) async {
    networkChecks.add(revision);
    return jsonEncode({
      'valid': !rejectCheck,
      'explanation': 'Private check details',
    });
  }
}

void main() {
  testWidgets('a missing target keeps the route and retries without details', (
    tester,
  ) async {
    final bridge = _NetworkRetryBridge()
      ..networkSettingsValue =
          '{"revision":3,"configuration":{"default_egress":{"kind":"inherit"},"proxies":[],"overrides":[{"scope":{"kind":"provider","id":"work"},"binding":{"kind":"direct"}}]}}'
      ..networkTargetsValue =
          '[{"scope":{"kind":"provider","id":"work"},"label":"Work service"},{"scope":{"kind":"provider","id":"other"},"label":"Other service"},{"scope":{"kind":"provider","id":"paused"},"label":"Paused service","unavailable":"Private target details"}]';
    await open(tester, bridge);
    expect(bridge.targetReads, 1);
    expect(find.text('Direct'), findsOneWidget);
    expect(find.text('Saved target is not available'), findsNothing);
    expect(find.textContaining('Private target read'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(bridge.targetReads, 2);
    expect(find.text('Work service'), findsOneWidget);
    expect(find.text('Direct'), findsOneWidget);
    await tester.tap(find.text('Add route'));
    await tester.pumpAndSettle();
    expect(find.text('Paused service'), findsOneWidget);
    expect(find.textContaining('Private target details'), findsNothing);
  });

  testWidgets(
    'check and proxy opening report only their final action feedback',
    (tester) async {
      final bridge = _NetworkRetryBridge();
      await open(tester, bridge);
      await tester.tap(find.text('More settings'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Check settings'));
      await tester.pumpAndSettle();
      expect(
        find.widgetWithText(PhoneSettingsToast, "Couldn't check. Try again."),
        findsOneWidget,
      );
      bridge.rejectCheck = false;
      await tester.tap(find.text('Check settings'));
      await tester.pumpAndSettle();
      expect(bridge.networkChecks, [3, 3]);
      expect(find.byType(PhoneSettingsToast), findsNothing);
      await tester.tap(find.byTooltip('Close'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Add proxy'));
      await tester.pump();
      expect(find.byType(PhoneSettingsToast), findsNothing);
      await tester.pump(const Duration(seconds: 1));
      await tester.pump(const Duration(seconds: 2));
      await tester.pumpAndSettle();
      expect(bridge.secretReads, 3);
      expect(
        find.widgetWithText(
          PhoneSettingsToast,
          "Couldn't open the proxy. Try again.",
        ),
        findsOneWidget,
      );
      expect(find.textContaining('Private'), findsNothing);
    },
  );

  testWidgets(
    'empty network uses the real default and has no invented services',
    (tester) async {
      final bridge = FakeBridge();
      await open(tester, bridge);
      expect(find.text('System default'), findsOneWidget);
      expect(find.text('No proxies'), findsOneWidget);
      expect(find.text('Everything uses the default route'), findsOneWidget);
      expect(
        tester
            .widget<OutlinedButton>(
              find.widgetWithText(OutlinedButton, 'Add route'),
            )
            .onPressed,
        isNull,
      );
      expect(bridge.networkSaves, isEmpty);
    },
  );

  testWidgets(
    'proxy edits stay local until saved against the observed revision',
    (tester) async {
      final bridge = FakeBridge();
      await open(tester, bridge);
      await addProxy(tester);
      expect(find.text('Office'), findsOneWidget);
      expect(bridge.networkSaves, isEmpty);
      await tester.ensureVisible(find.text('Save'));
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      final request = jsonDecode(bridge.networkSaves.single);
      expect(request['expected_revision'], 3);
      final proxy = request['configuration']['proxies'].single;
      expect(proxy['label'], 'Office');
      expect(proxy['url'], 'https://proxy.example.com:8080');
      expect(proxy['password'], null);
      expect(find.text('Save'), findsNothing);
    },
  );

  testWidgets('proxy passwords are created as scoped write-only secrets', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await open(tester, bridge);
    await tester.tap(find.text('Add proxy'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextFormField).at(0), 'Office');
    await tester.enterText(
      find.byType(TextFormField).at(1),
      'https://proxy.example.com',
    );
    await tester.enterText(find.byType(TextFormField).at(2), 'alice');
    await tester.tap(find.text('New secret'));
    await tester.pumpAndSettle();
    await tester.enterText(
      find.widgetWithText(TextFormField, 'Name').last,
      'PROXY_PASSWORD',
    );
    await tester.enterText(
      find.widgetWithText(TextFormField, 'Value'),
      'private-password',
    );
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    final secret = jsonDecode(bridge.secretSaves.single);
    expect(secret['replacement'], 'private-password');
    expect(secret['definition']['project_id'], null);
    await tester.tap(find.text('Done'));
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    final request = jsonDecode(bridge.networkSaves.single);
    final proxy = request['configuration']['proxies'].single;
    expect(proxy['password'], {'id': secret['id'], 'revision': 1});
    expect(secret['definition']['consumers'], [
      {'kind': 'proxy_password', 'id': proxy['id'], 'slot': 'password'},
    ]);
    expect(bridge.networkSaves.single, isNot(contains('private-password')));
  });

  testWidgets('a rejected password save keeps both proxy and secret drafts', (
    tester,
  ) async {
    final bridge = FakeBridge()..secretSaveFails = true;
    await open(tester, bridge);
    await tester.tap(find.text('Add proxy'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextFormField).at(0), 'Office');
    await tester.tap(find.text('New secret'));
    await tester.pumpAndSettle();
    await tester.enterText(
      find.widgetWithText(TextFormField, 'Name').last,
      'PASSWORD',
    );
    await tester.enterText(find.widgetWithText(TextFormField, 'Value'), 'kept');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text("Couldn't save. Try again."), findsOneWidget);
    expect(find.textContaining('Secret changed elsewhere.'), findsNothing);
    expect(
      tester
          .widget<TextFormField>(find.widgetWithText(TextFormField, 'Value'))
          .controller!
          .text,
      'kept',
    );
    expect(bridge.secretSaves, isEmpty);
    await tester.tap(find.text('Cancel').last);
    await tester.pumpAndSettle();
    expect(
      tester
          .widget<TextFormField>(find.byType(TextFormField).at(0))
          .controller!
          .text,
      'Office',
    );
    expect(bridge.networkSaves, isEmpty);
  });

  testWidgets('username without a password is rejected at the field', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await open(tester, bridge);
    await tester.tap(find.text('Add proxy'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextFormField).at(0), 'Office');
    await tester.enterText(
      find.byType(TextFormField).at(1),
      'https://proxy.example.com',
    );
    await tester.enterText(find.byType(TextFormField).at(2), 'alice');
    await tester.tap(find.text('Done'));
    await tester.pumpAndSettle();
    expect(
      find.widgetWithText(
        PhoneSettingsDropdown<String>,
        'Add the password too.',
      ),
      findsOneWidget,
    );
    expect(find.byType(PhoneSettingsToast), findsNothing);
    expect(bridge.networkSaves, isEmpty);
    expect(bridge.secretSaves, isEmpty);
  });

  testWidgets('invalid proxy addresses keep the sheet and draft open', (
    tester,
  ) async {
    await open(tester, FakeBridge());
    await tester.tap(find.text('Add proxy'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextFormField).at(0), 'Office');
    await tester.enterText(
      find.byType(TextFormField).at(1),
      'https://user:password@proxy.example.com',
    );
    await tester.tap(find.text('Done'));
    await tester.pumpAndSettle();
    expect(
      find.text('Enter an HTTP(S) address without credentials.'),
      findsOneWidget,
    );
    expect(find.text('Office'), findsOneWidget);
  });

  testWidgets(
    'a save conflict keeps proxy changes and permits discard and reload',
    (tester) async {
      final bridge = FakeBridge()..networkSaveFails = true;
      await open(tester, bridge);
      await addProxy(tester);
      await tester.ensureVisible(find.text('Save'));
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(
        find.widgetWithText(
          PhoneSettingsToast,
          "Couldn't save the proxy. Try again.",
        ),
        findsOneWidget,
      );
      expect(
        find.textContaining('Network settings changed elsewhere.'),
        findsNothing,
      );
      expect(find.text('Office'), findsOneWidget);
      expect(bridge.networkSaves, isEmpty);
      await tester.ensureVisible(find.text('Discard'));
      await tester.tap(find.text('Discard'));
      await tester.pumpAndSettle();
      expect(find.text('No proxies'), findsOneWidget);
      expect(find.text('Office'), findsNothing);
      expect(find.byType(PhoneSettingsToast), findsNothing);
    },
  );

  testWidgets('service routes use configured target IDs and can be removed', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..networkTargetsValue =
          '[{"scope":{"kind":"provider","id":"openai"},"label":"Provider OpenAI","unavailable":null}]';
    await open(tester, bridge);
    await tester.tap(find.text('Add route'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Provider OpenAI'));
    await tester.pumpAndSettle();
    await tester.scrollUntilVisible(find.text('Save'), 200);
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    final request = jsonDecode(bridge.networkSaves.single);
    expect(request['configuration']['overrides'], [
      {
        'scope': {'kind': 'provider', 'id': 'openai'},
        'binding': {'kind': 'inherit'},
      },
    ]);
    await tester.tap(find.byTooltip('Remove route'));
    await tester.pumpAndSettle();
    expect(find.text('Everything uses the default route'), findsOneWidget);
  });
}
