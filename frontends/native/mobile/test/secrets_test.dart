import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/secrets_page.dart';

import 'support/fake_bridge.dart';

Future<void> pump(WidgetTester tester, Widget page) async {
  await tester.pumpWidget(MaterialApp(home: page));
  await tester.pumpAndSettle();
}

class _SecretReadBridge extends FakeBridge {
  int reads = 0;

  @override
  Future<List<api.SecretRow>> secretsList(String machineId) async {
    if (++reads == 2) throw StateError('private secret lookup');
    return super.secretsList(machineId);
  }
}

void main() {
  testWidgets('secrets show only expiry and revocation, never a value', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..secretsValue = [
        api.SecretRow(
          name: 'GITHUB_TOKEN',
          state: 'Expired',
          id: 'github',
          revision: 1,
          definition:
              '{"name":"GITHUB_TOKEN","project_id":null,"expires_at":1,"consumers":[]}',
        ),
        api.SecretRow(
          name: 'OLD_KEY',
          state: 'Revoked',
          id: 'old',
          revision: 2,
          definition: '{"name":"OLD_KEY"}',
        ),
        api.SecretRow(
          name: 'API_KEY',
          state: 'private diagnostic',
          id: 'key',
          revision: 1,
          definition: '{"name":"API_KEY"}',
        ),
      ];
    await pump(tester, SecretsPage(bridge: bridge, machineId: 'desk'));

    expect(find.text('GITHUB_TOKEN'), findsOneWidget);
    expect(find.text('API_KEY'), findsOneWidget);
    expect(find.text('Expired'), findsOneWidget);
    expect(find.text('Revoked'), findsOneWidget);
    expect(find.text('private diagnostic'), findsNothing);
    expect(find.byType(TextField), findsNothing);
  });

  testWidgets('a failed refresh keeps secret names and quietly retries', (
    tester,
  ) async {
    final bridge = _SecretReadBridge()
      ..secretsValue = [
        api.SecretRow(
          name: 'API_KEY',
          state: 'Configured',
          id: 'key',
          revision: 1,
          definition: '{"name":"API_KEY"}',
        ),
      ];
    await pump(tester, SecretsPage(bridge: bridge, machineId: 'desk'));
    final refresh = tester.widget<RefreshIndicator>(
      find.byType(RefreshIndicator),
    );
    await refresh.onRefresh();
    await tester.pump();
    expect(bridge.reads, 2);
    expect(find.text('API_KEY'), findsOneWidget);
    expect(find.textContaining('private secret lookup'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    await tester.pump();
    expect(bridge.reads, 3);
    expect(find.text('API_KEY'), findsOneWidget);
  });

  testWidgets(
    'adding a secret sends write-only input without reading a value',
    (tester) async {
      final bridge = FakeBridge();
      await pump(tester, SecretsPage(bridge: bridge, machineId: 'desk'));
      await tester.tap(find.text('+ Add secret'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextFormField).at(0), 'API_KEY');
      await tester.enterText(find.byType(TextFormField).at(1), 'private-key');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      final request = jsonDecode(bridge.secretSaves.single);
      expect(request['expected_revision'], null);
      expect(request['definition']['name'], 'API_KEY');
      expect(request['replacement'], 'private-key');
      expect(find.byType(TextFormField), findsNothing);
    },
  );

  testWidgets('secret save failure preserves the draft and metadata', (
    tester,
  ) async {
    final bridge = FakeBridge()..secretSaveFails = true;
    await pump(tester, SecretsPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.text('+ Add secret'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextFormField).at(0), 'API_KEY');
    await tester.enterText(find.byType(TextFormField).at(1), 'private-key');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text("Couldn't save. Try again."), findsOneWidget);
    expect(find.textContaining('Secret changed elsewhere.'), findsNothing);
    final input = tester.widget<TextFormField>(
      find.byType(TextFormField).at(1),
    );
    expect(input.controller!.text, 'private-key');
    expect(bridge.secretSaves, isEmpty);
  });

  testWidgets('revoking requires confirmation and uses the observed revision', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..secretsValue = [
        api.SecretRow(
          name: 'API_KEY',
          state: 'Configured',
          id: 'key',
          revision: 7,
          definition:
              '{"name":"API_KEY","project_id":null,"expires_at":null,"consumers":[]}',
        ),
      ];
    await pump(tester, SecretsPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.text('API_KEY'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Revoke'));
    await tester.pumpAndSettle();
    expect(bridge.secretRevokes, isEmpty);
    await tester.tap(find.widgetWithText(FilledButton, 'Revoke'));
    await tester.pumpAndSettle();
    expect(bridge.secretRevokes, [('key', 7)]);
  });

  testWidgets('project scope reads and creates secrets for that project', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pump(
      tester,
      SecretsPage(bridge: bridge, machineId: 'desk', projectId: 42),
    );
    await tester.tap(find.text('This project'));
    await tester.pumpAndSettle();
    expect(bridge.projectSecretReads, [42]);
    await tester.tap(find.text('+ Add secret'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextFormField).at(0), 'PROJECT_KEY');
    await tester.enterText(find.byType(TextFormField).at(1), 'private');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(
      jsonDecode(bridge.secretSaves.single)['definition']['project_id'],
      '42',
    );
  });

  testWidgets('an empty secret list says so', (tester) async {
    await pump(tester, SecretsPage(bridge: FakeBridge(), machineId: 'desk'));

    expect(find.text('No secrets yet'), findsOneWidget);
  });
}
