import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/agents_page.dart';
import 'package:kanto/src/settings/pools_models_page.dart';
import 'package:kanto/src/settings/tools_permissions_page.dart';
import 'package:kanto/src/settings/phone_settings_detail.dart';
import 'package:kanto/src/settings/phone_preferences.dart';

import 'support/fake_bridge.dart';

Future<void> pump(WidgetTester tester, Widget page) async {
  await tester.pumpWidget(MaterialApp(home: page));
  await tester.pumpAndSettle();
}

Finder _toolSwitch(String title) => find.descendant(
  of: find.widgetWithText(PhoneSettingsTile, title),
  matching: find.byType(Switch),
);

Finder get _ruleMenu => find.byType(DropdownButtonFormField<api.PhoneRule>);

Future<void> _chooseBlock(WidgetTester tester) async {
  await tester.tap(_ruleMenu);
  await tester.pumpAndSettle();
  await tester.tap(find.text('Block').last);
  await tester.pumpAndSettle();
}

class _PoolReadBridge extends FakeBridge {
  int listReads = 0;
  int formReads = 0;

  @override
  Future<List<api.PoolRow>> poolRows(String machineId) async {
    if (++listReads == 1) throw StateError('private list marker');
    return super.poolRows(machineId);
  }

  @override
  Future<String> poolForm(String machineId) async {
    if (++formReads == 1) throw StateError('private form marker');
    return super.poolForm(machineId);
  }
}

class _ToolReadBridge extends FakeBridge {
  bool failRuleRead = false;
  bool failProviderRead = false;
  int ruleReads = 0;
  int providerReads = 0;

  @override
  Future<List<api.ToolRuleRow>> toolRules(String machineId) async {
    ruleReads++;
    if (failRuleRead) throw StateError('private rule lookup');
    return super.toolRules(machineId);
  }

  @override
  Future<String> providerTools(String machineId) async {
    providerReads++;
    if (failProviderRead) throw StateError('private provider lookup');
    return super.providerTools(machineId);
  }
}

void main() {
  testWidgets('provider changes stay locked until a refresh succeeds', (
    tester,
  ) async {
    final bridge = _ToolReadBridge()
      ..settingsSaveFails = true
      ..providerToolsValue = jsonEncode([
        {
          'name': 'web_search',
          'label': 'Web search',
          'provider_id': 'openai',
          'provider_label': 'OpenAI',
          'enabled': true,
          'account_id': 'work',
          'accounts': [
            {'id': 'work', 'label': 'Work'},
            {'id': 'home', 'label': 'Home'},
          ],
        },
      ]);
    await pump(tester, ToolsPermissionsPage(bridge: bridge, machineId: 'desk'));
    final toggle = _toolSwitch('Web search');
    bridge.failProviderRead = true;
    await tester.tap(toggle);
    await tester.pumpAndSettle();
    expect(find.text("Couldn't save. Try again."), findsOneWidget);
    expect(find.textContaining('Save failed'), findsNothing);
    expect(bridge.providerReads, 2);
    expect(bridge.providerToolChanges, isEmpty);
    expect(tester.widget<Switch>(toggle).onChanged, isNull);
    expect(find.text('Web search'), findsOneWidget);
    expect(find.textContaining('private provider lookup'), findsNothing);

    bridge.failProviderRead = false;
    bridge.settingsSaveFails = false;
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    await tester.tap(toggle);
    await tester.pumpAndSettle();
    expect(bridge.providerReads, 4);
    expect(jsonDecode(bridge.providerToolChanges.single), {
      'tool_name': 'web_search',
      'expected_account_id': 'work',
      'expected_enabled': true,
      'account_id': 'work',
      'enabled': false,
    });
  });

  testWidgets('rule details keep grant and rule edits after a save fails', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..toolRulesValue = [
        api.ToolRuleRow(
          tool: 'exec_command',
          enabled: true,
          granted: false,
          rule: api.PhoneRule.allow,
        ),
      ]
      ..toolRuleError = 'Permission denied';
    await pump(tester, ToolsPermissionsPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.text('Run commands'));
    await tester.pumpAndSettle();
    final grantedSwitch = find.descendant(
      of: find.widgetWithText(PhoneSettingsTile, 'Granted'),
      matching: find.byType(Switch),
    );
    await tester.tap(grantedSwitch);
    await _chooseBlock(tester);
    await tester.tap(find.text('Done'));
    await tester.pumpAndSettle();

    expect(find.textContaining('Permission denied'), findsNothing);
    expect(
      find.descendant(
        of: find.widgetWithText(Row, 'Done'),
        matching: find.text("Couldn't save. Try again."),
      ),
      findsOneWidget,
    );
    expect(tester.widget<Switch>(grantedSwitch).value, isTrue);
    expect(find.text('Block'), findsOneWidget);
    expect(bridge.toolRuleChanges, isEmpty);

    bridge.toolRuleError = null;
    await tester.tap(find.text('Done'));
    await tester.pumpAndSettle();
    final change = bridge.toolRuleChanges.single;
    expect(change.granted, isTrue);
    expect(change.choice, api.PhoneRule.block);
    expect(change.enabled, isTrue);
    expect(find.text('Done'), findsNothing);
  });

  testWidgets('pools show their routing, their tags and their member count', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..poolsValue = [
        api.PoolRow(
          id: 'pool-1',
          label: 'Main pool',
          routing: 'ordered',
          paused: true,
          retired: false,
          members: 3,
        ),
      ];
    await pump(tester, PoolsModelsPage(bridge: bridge, machineId: 'machine-a'));

    expect(find.text('Main pool'), findsOneWidget);
    expect(find.text('Ordered · 3 members · Paused'), findsOneWidget);
  });

  testWidgets('search filters all saved pools without changing them', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..poolsValue = [
        for (var i = 0; i < 12; i++)
          api.PoolRow(
            id: 'pool-$i',
            label: 'Pool $i',
            routing: 'In order',
            paused: false,
            retired: false,
            members: 2,
          ),
      ];
    await pump(tester, PoolsModelsPage(bridge: bridge, machineId: 'machine-a'));
    await tester.enterText(find.byType(TextField), 'pOoL 11');
    await tester.pumpAndSettle();
    expect(find.text('Pool 11'), findsOneWidget);
    expect(find.text('Pool 0'), findsNothing);
    await tester.enterText(find.byType(TextField), 'missing');
    await tester.pumpAndSettle();
    expect(find.text('Create a pool'), findsOneWidget);
    await tester.enterText(find.byType(TextField), '');
    await tester.pumpAndSettle();
    expect(find.text('Pool 0'), findsOneWidget);
    expect(bridge.poolsValue, hasLength(12));
  });

  testWidgets('pool reads recover and the form saves its edited limits', (
    tester,
  ) async {
    final bridge = _PoolReadBridge();
    await pump(tester, PoolsModelsPage(bridge: bridge, machineId: 'machine-a'));
    expect(find.textContaining('private list marker'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    expect(
      find.text('Share one model across several accounts'),
      findsOneWidget,
    );

    await tester.tap(find.text('Create a pool'));
    await tester.pumpAndSettle();
    final toast = find.text("Couldn't open the pool. Try again.");
    expect(toast, findsOneWidget);
    expect(find.textContaining('private form marker'), findsNothing);
    await tester.tap(find.text('+ New pool'));
    await tester.pumpAndSettle();
    expect(toast, findsNothing);
    expect(bridge.formReads, 2);

    for (final (label, value) in [
      ('Name', 'Shared model'),
      ('Try other accounts', '2'),
      ('Requests at once', '8'),
      ('Max queue wait', '45'),
    ]) {
      final field = find.widgetWithText(TextFormField, label);
      await tester.ensureVisible(field);
      await tester.enterText(field, value);
    }
    await tester.ensureVisible(find.text('Save pool'));
    await tester.tap(find.text('Save pool'));
    await tester.pumpAndSettle();
    final draft = jsonDecode(bridge.savedPools.single)['draft'];
    expect(draft['label'], 'Shared model');
    expect(draft['max_alternates'], 2);
    expect(draft['limits']['concurrent_operations'], 8);
    expect(draft['queue_deadline_seconds'], 45);
    expect(draft['strategy'], 'quota_aware');
    expect(draft['reset_policy'], 'manual_only');
    expect(bridge.listReads, 3);
    expect(find.text('Save pool'), findsNothing);
  });

  testWidgets('agents show their independent chat and subagent roles', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..agentsValue = [
        api.AgentRow(
          modelReadiness: api.AgentModelReadiness.notSelected,
          id: 'agent-1',
          name: 'Reviewer',
          role: 'Subagent',
          description: 'Reviews changes',
          modelLine: 'OpenAI · gpt-5',
          icon: 'agent',
        ),
      ];
    await pump(tester, AgentsPage(bridge: bridge, machineId: 'machine-a'));

    expect(find.text('Reviewer'), findsOneWidget);
    expect(find.text('Subagent'), findsOneWidget);
    expect(find.text('New agent'), findsOneWidget);
    bridge.agentEditor = const api.AgentEditor(
      modelReadiness: api.AgentModelReadiness.notSelected,
      revision: 1,
      id: 'agent-1',
      name: 'Reviewer',
      main: false,
      subagent: true,
      description: 'Reviews changes',
      provider: 'openai',
      model: 'gpt-5',
      thinking: '',
      instructions: '',
      icon: 'agent',
    );
    await tester.tap(find.text('Reviewer'));
    await tester.pumpAndSettle();
    expect(find.text('Reviews changes'), findsOneWidget);
    expect(find.text('Use as a subagent'), findsOneWidget);
    await tester.tap(find.text('Model'));
    await tester.pumpAndSettle();
    expect(find.text('Saved model'), findsOneWidget);
    expect(find.text('gpt-5'), findsNothing);
  });

  testWidgets('a tool rule offers Allow and Block', (tester) async {
    final bridge = FakeBridge()
      ..toolRulesValue = [
        api.ToolRuleRow(
          tool: 'shell',
          enabled: true,
          granted: false,
          rule: api.PhoneRule.allow,
        ),
      ];
    await pump(
      tester,
      ToolsPermissionsPage(bridge: bridge, machineId: 'machine-a'),
    );

    await tester.tap(find.text('shell'));
    await tester.pumpAndSettle();
    expect(find.text('shell'), findsNWidgets(2));
    await tester.tap(_ruleMenu);
    await tester.pumpAndSettle();
    expect(find.text('Allow'), findsWidgets);
    expect(find.text('Block'), findsOneWidget);
  });

  testWidgets('a successful rule write retries a failed refresh quietly', (
    tester,
  ) async {
    final bridge = _ToolReadBridge()
      ..toolRulesValue = [
        api.ToolRuleRow(
          tool: 'shell',
          enabled: true,
          granted: false,
          rule: api.PhoneRule.allow,
        ),
      ];
    await pump(
      tester,
      ToolsPermissionsPage(bridge: bridge, machineId: 'machine-a'),
    );

    bridge.failRuleRead = true;
    await tester.tap(_toolSwitch('shell'));
    await tester.pumpAndSettle();
    expect(find.text('shell'), findsOneWidget);
    expect(find.textContaining('private rule lookup'), findsNothing);
    expect(find.byType(PhoneSettingsToast), findsNothing);
    bridge.failRuleRead = false;
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(bridge.ruleReads, 3);

    final change = bridge.toolRuleChanges.single;
    expect(change.tool, 'shell');
    expect(change.enabled, isFalse);
    expect(change.granted, isFalse);
    expect(change.choice, api.PhoneRule.block);
  });

  testWidgets('choosing Block saves it for the rule', (tester) async {
    final bridge = FakeBridge()
      ..toolRulesValue = [
        api.ToolRuleRow(
          tool: 'shell',
          enabled: true,
          granted: false,
          rule: api.PhoneRule.allow,
        ),
      ];
    await pump(
      tester,
      ToolsPermissionsPage(bridge: bridge, machineId: 'machine-a'),
    );

    await tester.tap(find.text('shell'));
    await tester.pumpAndSettle();
    await _chooseBlock(tester);
    await tester.tap(find.text('Done'));
    await tester.pumpAndSettle();

    expect(bridge.toolRuleChanges.single.choice, api.PhoneRule.block);
  });

  testWidgets(
    'a rejected tool switch stays unchanged and shows one safe message',
    (tester) async {
      final bridge = FakeBridge()
        ..toolRulesValue = [
          api.ToolRuleRow(
            tool: 'shell',
            enabled: true,
            granted: false,
            rule: api.PhoneRule.allow,
          ),
        ]
        ..toolRuleError = 'That tool has no rule to change.';
      await pump(
        tester,
        ToolsPermissionsPage(bridge: bridge, machineId: 'machine-a'),
      );

      await tester.tap(_toolSwitch('shell'));
      await tester.pumpAndSettle();

      expect(
        find.textContaining('That tool has no rule to change.'),
        findsNothing,
      );
      expect(find.text("Couldn't save. Try again."), findsOneWidget);
      expect(find.byType(SnackBar), findsOneWidget);
      expect(tester.widget<Switch>(_toolSwitch('shell')).value, isTrue);
      expect(bridge.toolRuleChanges, isEmpty);
    },
  );

  testWidgets('Internet access saves and rolls back a rejected change', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pump(tester, ToolsPermissionsPage(bridge: bridge, machineId: 'desk'));
    final toggle = _toolSwitch('Internet access');

    await tester.tap(toggle);
    await tester.pumpAndSettle();
    expect(bridge.internetValue, isFalse);

    final save = Completer<void>();
    bridge.onSetInternet = (_) => save.future;
    await tester.tap(toggle);
    await tester.pump();
    expect(tester.widget<Switch>(toggle).value, isTrue);
    save.completeError(StateError('private internet write'));
    await tester.pumpAndSettle();

    expect(tester.widget<Switch>(toggle).value, isFalse);
    expect(
      find.widgetWithText(SnackBar, "Couldn't save. Try again."),
      findsOneWidget,
    );
  });
}
