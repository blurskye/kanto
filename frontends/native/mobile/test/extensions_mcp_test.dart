import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show Int64List;
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/settings/phone_settings_dropdown.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/extensions_mcp_page.dart';

import 'support/fake_bridge.dart';

Future<void> pump(WidgetTester tester, Widget page) async {
  await tester.pumpWidget(MaterialApp(home: page));
  await tester.pumpAndSettle();
}

class _ExtensionReadBridge extends FakeBridge {
  int reads = 0;

  @override
  Future<api.PhoneMcpPage> mcpList(String machineId, {String? after}) async {
    if (++reads == 1) throw StateError('private server lookup');
    return super.mcpList(machineId, after: after);
  }
}

void main() {
  testWidgets('server reads recover silently without showing discovery', (
    tester,
  ) async {
    final bridge = _ExtensionReadBridge()
      ..extensionsValue = [
        api.PhoneExtensionView(
          reference: api.PhoneExtensionRef(id: 'github', revision: 1),
          name: 'Github helper',
          version: '1.2.0',
          kind: 'Plugin',
          enabled: true,
          availableTools: ['read', 'write'],
          grantedTools: ['read', 'write'],
          instructionsGranted: false,
          digest: 'digest',
          versions: Int64List.fromList([1]),
        ),
      ]
      ..mcpValue = [
        api.PhoneMcpServer(
          reference: api.PhoneMcpRef(id: 'docs', revision: 1),
          name: 'docs-server',
          definition: '{}',
          enabled: false,
          tools: [
            for (final name in ['read', 'search', 'list'])
              api.PhoneMcpTool(name: name, description: '', inputSchema: '{}'),
          ],
          grantedTools: ['read'],
          discovery: 'Private discovery detail',
        ),
      ];
    await pump(tester, ExtensionsMcpPage(bridge: bridge, machineId: 'desk'));

    expect(find.text('Github helper'), findsOneWidget);
    expect(
      find.textContaining('Plugin · Version 1.2.0 · 2 tools allowed'),
      findsOneWidget,
    );
    expect(bridge.reads, 1);
    expect(find.text('docs-server'), findsNothing);
    expect(find.textContaining('private server lookup'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    await tester.pump();
    expect(bridge.reads, 2);
    expect(find.text('docs-server'), findsOneWidget);
    expect(find.text('3 tools · 1 granted'), findsOneWidget);
    expect(find.textContaining('Private discovery detail'), findsNothing);
    expect(find.text('Off'), findsOneWidget);
    expect(find.byType(Switch), findsNothing);
  });

  testWidgets('advanced server settings keep the project and secret binding', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..botProjectsValue = const [
        api.ProjectChoice(value: 'proj-42', label: 'Team docs'),
      ];
    await pump(tester, ExtensionsMcpPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.text('+ Add server'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Remote'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Local command').last);
    await tester.pumpAndSettle();
    await tester.enterText(find.widgetWithText(TextFormField, 'Name'), 'Docs');
    await tester.enterText(
      find.widgetWithText(TextFormField, 'Command'),
      'docs',
    );
    await tester.ensureVisible(find.text('Advanced'));
    await tester.tap(find.text('Advanced'));
    await tester.pumpAndSettle();
    final project = find.widgetWithText(
      PhoneSettingsDropdown<String>,
      'Project',
    );
    await tester.ensureVisible(project);
    await tester.tap(project);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Team docs').last);
    await tester.pumpAndSettle();
    expect(find.text('proj-42'), findsNothing);
    final binding = {
      'name': 'API_KEY',
      'secret': {'id': 'team-key', 'revision': 7},
    };
    final secrets = find.widgetWithText(TextFormField, 'Secrets');
    await tester.ensureVisible(secrets);
    await tester.enterText(secrets, jsonEncode([binding]));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    final saved = jsonDecode(bridge.savedMcpServers.single);
    expect(saved['definition']['transport']['project_id'], 'proj-42');
    expect(saved['definition']['transport']['environment'], [binding]);
  });

  testWidgets('empty lists say so', (tester) async {
    await pump(
      tester,
      ExtensionsMcpPage(bridge: FakeBridge(), machineId: 'desk'),
    );

    expect(find.text('Nothing installed'), findsOneWidget);
    expect(find.text('No servers yet'), findsOneWidget);
  });
}
