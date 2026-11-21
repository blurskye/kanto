import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/provider_accounts_page.dart';

import 'support/fake_bridge.dart';

api.ProviderAccountRow accountRow({
  String label = 'Work key',
  String accountId = 'acct-1',
  bool enabled = true,
  int? revision = 4,
  bool canChange = true,
  String? pending,
  String? statusLine,
}) => api.ProviderAccountRow(
  providerId: 'openai',
  providerLabel: 'OpenAI',
  accountId: accountId,
  label: label,
  statusLine: statusLine ?? 'OpenAI · ${enabled ? 'Ready' : 'Disabled'}',
  enabled: enabled,
  revision: revision,
  canChange: canChange,
  pauseLabel: enabled ? 'Pause' : 'Resume',
  pending: pending,
);

Future<void> pumpAccounts(WidgetTester tester, FakeBridge bridge) async {
  await tester.pumpWidget(
    MaterialApp(
      home: ProviderAccountsPage(bridge: bridge, machineId: 'machine-a'),
    ),
  );
  await tester.pumpAndSettle();
}

class _ReadBridge extends FakeBridge {
  int accountReads = 0;
  int catalogReads = 0;

  @override
  Future<api.AccountsPage> providerAccountsPage(String machineId) async {
    if (++accountReads == 1) throw StateError('private accounts marker');
    return super.providerAccountsPage(machineId);
  }

  @override
  Future<List<api.ProviderChoice>> apiKeyProviders() async {
    if (++catalogReads == 1) throw StateError('private catalog marker');
    return super.apiKeyProviders();
  }
}

void main() {
  testWidgets('account and catalog reads recover quietly', (tester) async {
    final bridge = _ReadBridge()
      ..accountsPageValue = api.AccountsPage(accounts: [accountRow()])
      ..apiKeyProvidersValue = [
        api.ProviderChoice(id: 'openai', label: 'OpenAI'),
      ];
    await pumpAccounts(tester, bridge);
    expect(find.textContaining('private'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    expect(find.text('Work key'), findsOneWidget);

    await tester.tap(find.text('Add connection'));
    await tester.pumpAndSettle();
    expect(find.textContaining('private'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    expect(
      find.widgetWithText(DropdownButton<String>, 'OpenAI'),
      findsOneWidget,
    );
    expect(bridge.accountReads, 2);
    expect(bridge.catalogReads, 2);
  });

  testWidgets('shows the provider label and enabled state', (tester) async {
    final bridge = FakeBridge()
      ..accountsPageValue = api.AccountsPage(accounts: [accountRow()]);
    await pumpAccounts(tester, bridge);

    expect(find.text('Work key'), findsOneWidget);
    expect(find.text('OpenAI'), findsOneWidget);
    expect(find.text('OpenAI · Ready'), findsNothing);
    expect(tester.widget<Switch>(find.byType(Switch)).value, isTrue);
  });

  testWidgets('pausing sends the change with the revision the page read', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..accountsPageValue = api.AccountsPage(accounts: [accountRow()]);
    await pumpAccounts(tester, bridge);

    await tester.tap(find.byType(Switch));
    await tester.pumpAndSettle();

    final change = bridge.accountChanges.single;
    expect(change.enabled, isFalse);
    expect(change.revision, 4);
    expect(change.label, 'Work key');
  });

  testWidgets('a pending change blocks actions without showing diagnostics', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..accountsPageValue = api.AccountsPage(
        accounts: [
          accountRow(
            canChange: false,
            pending: 'private pending marker',
            statusLine: 'private status marker',
          ),
        ],
      );
    await pumpAccounts(tester, bridge);

    expect(find.textContaining('private'), findsNothing);
    expect(find.text('OpenAI'), findsOneWidget);
    final control = tester.widget<Switch>(find.byType(Switch));
    expect(control.onChanged, isNull);
  });

  testWidgets('search narrows the accounts shown', (tester) async {
    final bridge = FakeBridge()
      ..accountsPageValue = api.AccountsPage(
        accounts: [
          accountRow(),
          accountRow(label: 'Team key', accountId: 'acct-2'),
        ],
      );
    await pumpAccounts(tester, bridge);

    await tester.enterText(find.byType(TextField).first, 'Team');
    await tester.pumpAndSettle();

    expect(find.text('Team key'), findsOneWidget);
    expect(find.text('Work key'), findsNothing);
  });

  testWidgets(
    'a rejected connection keeps the label and key for a manual retry',
    (tester) async {
      final bridge = FakeBridge()
        ..apiKeyProvidersValue = [
          api.ProviderChoice(id: 'openai', label: 'OpenAI'),
        ];
      await pumpAccounts(tester, bridge);

      await tester.tap(find.text('Add connection'));
      await tester.pumpAndSettle();
      final label = find.widgetWithText(TextField, 'Connection label');
      final key = find.widgetWithText(TextField, 'API credential');
      await tester.enterText(label, 'Work connection');
      await tester.enterText(key, 'sk-test');
      await tester.pumpAndSettle();
      bridge.accountActionError = 'private save marker';
      await tester.tap(find.text('Save connection'));
      await tester.pumpAndSettle();

      expect(find.text("Couldn't sign in. Try again."), findsOneWidget);
      expect(find.textContaining('private save marker'), findsNothing);
      expect(
        tester.widget<TextField>(label).controller!.text,
        'Work connection',
      );
      expect(tester.widget<TextField>(key).controller!.text, 'sk-test');
      expect(bridge.connections, isEmpty);

      bridge.accountActionError = null;
      await tester.tap(find.text('Save connection'));
      await tester.pumpAndSettle();

      final connection = bridge.connections.single;
      expect(connection.providerId, 'openai');
      expect(connection.label, 'Work connection');
      expect(connection.credential, 'sk-test');
    },
  );

  testWidgets('switching providers never transfers a masked credential', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..apiKeyProvidersValue = [
        api.ProviderChoice(id: 'openai', label: 'OpenAI'),
        api.ProviderChoice(id: 'claude', label: 'Claude'),
      ];
    await pumpAccounts(tester, bridge);
    await tester.tap(find.text('Add connection'));
    await tester.pumpAndSettle();
    final credential = find.widgetWithText(TextField, 'API credential');
    await tester.enterText(credential, 'openai-secret');
    await tester.tap(find.widgetWithText(DropdownButton<String>, 'OpenAI'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Claude').last);
    await tester.pumpAndSettle();
    expect(tester.widget<TextField>(credential).controller!.text, isEmpty);
    expect(
      tester
          .widget<FilledButton>(
            find.widgetWithText(FilledButton, 'Save connection'),
          )
          .onPressed,
      isNull,
    );
    expect(bridge.connections, isEmpty);
    await tester.enterText(credential, 'anthropic-secret');
    await tester.pumpAndSettle();
    await tester.tap(find.text('Save connection'));
    await tester.pumpAndSettle();
    expect(bridge.connections.single.providerId, 'claude');
    expect(bridge.connections.single.credential, 'anthropic-secret');
  });

  testWidgets('removing an account asks first and then removes it', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..accountsPageValue = api.AccountsPage(accounts: [accountRow()]);
    await pumpAccounts(tester, bridge);

    await tester.tap(find.byTooltip('Remove Work key'));
    await tester.pumpAndSettle();
    expect(find.text('Remove Work key?'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await tester.pumpAndSettle();

    expect(bridge.removals.single.accountId, 'acct-1');
  });

  testWidgets(
    'rejected toggle and removal keep the account and show one toast',
    (tester) async {
      final bridge = FakeBridge()
        ..accountsPageValue = api.AccountsPage(accounts: [accountRow()])
        ..accountActionError = 'Change not confirmed';
      await pumpAccounts(tester, bridge);

      await tester.tap(find.byType(Switch));
      await tester.pumpAndSettle();

      final toast = find.text("Couldn't save. Try again.");
      expect(toast, findsOneWidget);
      expect(tester.widget<Switch>(find.byType(Switch)).value, isTrue);
      await tester.tap(find.byTooltip('Remove Work key'));
      await tester.pumpAndSettle();
      expect(toast, findsNothing);
      await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
      await tester.pumpAndSettle();
      expect(toast, findsNothing);
      expect(
        find.text("Couldn't remove the account. Try again."),
        findsOneWidget,
      );
      expect(find.text('Work key'), findsOneWidget);
      expect(find.textContaining('Change not confirmed'), findsNothing);
      expect(bridge.accountChanges, isEmpty);
      expect(bridge.removals, isEmpty);
    },
  );
}
