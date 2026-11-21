import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/hook_activity_page.dart';
import 'package:kanto/src/settings/hook_editor_page.dart';
import 'package:kanto/src/settings/hooks_page.dart';
import 'package:kanto/src/settings/skills_page.dart';
import 'package:kanto/src/settings/extensions_mcp_page.dart';
import 'package:kanto/src/settings/pools_models_page.dart';
import 'package:kanto/src/settings/connectors_page.dart';
import 'package:kanto/src/settings/schedules_page.dart';
import 'package:kanto/src/settings/schedule_create_page.dart';
import 'package:kanto/src/settings/phone_settings_detail.dart';
import 'package:kanto/src/settings/phone_settings_dropdown.dart';
import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';
import 'support/golden_fonts.dart';

Future<void> pump(WidgetTester tester, Widget page) async {
  tester.view.physicalSize = const Size(780, 1688);
  tester.view.devicePixelRatio = 2;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(
      theme: kantoTheme(Brightness.dark),
      debugShowCheckedModeBanner: !autoUpdateGoldenFiles,
      home: page,
    ),
  );
  await tester.pumpAndSettle();
}

class _HookBridge extends FakeBridge {
  _HookBridge() {
    hooks = [
      {
        'id': 'saved',
        'revision': 1,
        'enabled': true,
        'draft': {...newHookDraft(null), 'name': 'Saved hook'},
      },
    ];
  }

  bool failList = false;
  bool failActivity = false;
  bool failIdentity = false;
  int listReads = 0;
  int enableCalls = 0;
  int importCalls = 0;
  int testCalls = 0;
  String? testId;
  final tested = Completer<String>();
  String? recorded;

  @override
  Future<String> hooksList(String machineId) async {
    listReads++;
    if (failList) {
      failList = false;
      throw StateError('Private diagnostic');
    }
    return super.hooksList(machineId);
  }

  @override
  Future<String> hookIdentity(String machineId) async {
    if (failIdentity) throw StateError('Private diagnostic');
    return super.hookIdentity(machineId);
  }

  @override
  Future<String> enableHook(String machineId, String request) async {
    enableCalls++;
    throw StateError('Private diagnostic');
  }

  @override
  Future<String> importHooks(String machineId, String request) async {
    importCalls++;
    throw StateError('Private diagnostic');
  }

  @override
  Future<String> hookActivity(String machineId, String request) async {
    if (failActivity) {
      failActivity = false;
      throw StateError('Private diagnostic');
    }
    return jsonEncode({
      'invocations': recorded == null
          ? []
          : [
              {
                'id': 'invocation',
                'event_id': testId,
                'is_test': true,
                'event': 'before_success',
                'state': recorded,
                'summary': 'Private diagnostic',
                'started_at': 12,
                'definition_revision': 1,
                'duration_ms': 20,
                'output_withheld': true,
              },
            ],
    });
  }

  @override
  Future<String> testHook(String machineId, String request) {
    testCalls++;
    testId = jsonDecode(request)['operation_id'] as String;
    return tested.future;
  }
}

void main() {
  if (autoUpdateGoldenFiles) setUpAll(loadPhoneFonts);
  testWidgets('hook list recovers from a missed read without a message', (
    tester,
  ) async {
    final bridge = _HookBridge()..failList = true;
    await pump(tester, HooksPage(bridge: bridge, machineId: 'desk'));
    expect(find.textContaining('Private diagnostic'), findsNothing);
    expect(find.textContaining('Loading saved hooks'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(bridge.listReads, 2);
    expect(find.text('Saved hook'), findsOneWidget);
  });

  testWidgets('rejected hook toggle keeps the row and shows one message', (
    tester,
  ) async {
    final bridge = _HookBridge();
    await pump(tester, HooksPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.byType(Switch));
    await tester.pumpAndSettle();
    expect(bridge.enableCalls, 1);
    expect(find.text('Saved hook'), findsOneWidget);
    expect(tester.widget<Switch>(find.byType(Switch)).value, isTrue);
    expect(find.text("Couldn't turn the hook off. Try again."), findsOneWidget);
    expect(find.byType(SnackBar), findsNothing);
    if (autoUpdateGoldenFiles) {
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/capture_hooks_toggle.png'),
      );
    }
    expect(find.textContaining('Private diagnostic'), findsNothing);
  });

  testWidgets('hook import keeps malformed input with plain validation', (
    tester,
  ) async {
    await pump(tester, HooksPage(bridge: _HookBridge(), machineId: 'desk'));
    await tester.tap(find.text('Import'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).last, '{oops');
    await tester.tap(find.text('Preview definitions'));
    await tester.pumpAndSettle();
    expect(find.text('That JSON is not valid.'), findsOneWidget);
    expect(find.text('{oops'), findsOneWidget);
    expect(find.textContaining('FormatException'), findsNothing);
  });

  testWidgets('uncertain hook import cannot be sent twice', (tester) async {
    final bridge = _HookBridge();
    await pump(tester, HooksPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.text('Import'));
    await tester.pumpAndSettle();
    await tester.enterText(
      find.byType(TextField).last,
      jsonEncode([newHookDraft(null)]),
    );
    await tester.tap(find.text('Preview definitions'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Import disabled hooks'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Back — keep import text'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Import'));
    await tester.pumpAndSettle();
    expect(find.text("Couldn't confirm the import."), findsOneWidget);
    expect(find.textContaining('Private diagnostic'), findsNothing);
    expect(
      tester
          .widget<FilledButton>(
            find.widgetWithText(FilledButton, 'Import disabled hooks'),
          )
          .onPressed,
      isNull,
    );
    expect(bridge.importCalls, 1);
  });

  testWidgets('hook editor keeps invalid fields and rejected edits', (
    tester,
  ) async {
    final bridge = _HookBridge()..failIdentity = true;
    await pump(
      tester,
      HookEditorPage(bridge: bridge, machineId: 'desk', id: 'new'),
    );
    await tester.tap(find.text('More settings'));
    await tester.pumpAndSettle();
    final order = find.byKey(const ValueKey('Order'));
    final tools = find.byKey(const ValueKey('Tools'));
    final save = find.text('Save hook');
    await tester.ensureVisible(tools);
    await tester.enterText(tools, '[');
    await tester.scrollUntilVisible(
      order,
      120,
      scrollable: find.byType(Scrollable).first,
    );
    await tester.enterText(order, 'many');
    await tester.scrollUntilVisible(
      save,
      120,
      scrollable: find.byType(Scrollable).first,
    );
    await tester.tap(save);
    await tester.pumpAndSettle();
    expect(find.text('Check the fields and try again.'), findsOneWidget);
    expect(bridge.hookSaves, isEmpty);
    await tester.ensureVisible(tools);
    await tester.enterText(tools, '[]');
    await tester.ensureVisible(save);
    await tester.tap(save);
    await tester.pumpAndSettle();
    expect(find.text('Check the fields and try again.'), findsOneWidget);
    await tester.ensureVisible(order);
    await tester.enterText(order, '4');
    await tester.ensureVisible(save);
    await tester.tap(save);
    await tester.pumpAndSettle();
    expect(find.text("Couldn't save the hook. Try again."), findsOneWidget);
    expect(tester.widget<TextField>(order).controller!.text, '4');
    expect(find.textContaining('Private diagnostic'), findsNothing);
  });

  testWidgets(
    'hook editor saves the selected project and exact filters and order',
    (tester) async {
      final bridge = _HookBridge()
        ..botProjectsValue = const [
          api.ProjectChoice(value: 'p-2', label: 'Project two'),
        ];
      await pump(
        tester,
        HookEditorPage(bridge: bridge, machineId: 'desk', id: 'new'),
      );
      await tester.tap(
        find.widgetWithText(DropdownButtonFormField<String>, 'Project'),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('Project two'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('More settings'));
      await tester.pumpAndSettle();
      final order = find.byKey(const ValueKey('Order'));
      final tools = find.byKey(const ValueKey('Tools'));
      final save = find.text('Save hook');
      await tester.ensureVisible(tools);
      await tester.enterText(tools, '["terminal"]');
      await tester.scrollUntilVisible(
        order,
        120,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.enterText(order, '4');
      await tester.scrollUntilVisible(
        save,
        120,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.tap(save);
      await tester.pumpAndSettle();
      final expected = newHookDraft(null);
      expected['filter']['tool_kinds'] = ['terminal'];
      expected['order'] = 4;
      expected['action']['check']['directory_id'] = 'p-2';
      expect(bridge.hookSaves.single['draft'], expected);
    },
  );

  testWidgets(
    'hook activity retries quietly and confirms an uncertain test without replay',
    (tester) async {
      final bridge = _HookBridge()..failActivity = true;
      await pump(
        tester,
        HookActivityPage(
          bridge: bridge,
          machineId: 'desk',
          row: bridge.hooks.single,
        ),
      );
      expect(find.textContaining('Private diagnostic'), findsNothing);
      await tester.pump(const Duration(seconds: 1));
      await tester.pumpAndSettle();
      expect(find.text('No activity yet'), findsOneWidget);
      await tester.tap(find.text('Test saved action…'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Run test action'));
      await tester.pumpAndSettle();
      const message = "Couldn't get the test result.";
      expect(find.text(message), findsNothing);
      bridge.recorded = 'pending';
      bridge.tested.completeError(StateError('Private diagnostic'));
      await tester.pumpAndSettle();
      expect(find.textContaining('Waiting'), findsOneWidget);
      expect(find.text(message), findsNothing);
      bridge.recorded = 'unknown';
      bridge.machineUpdates.add(
        const api.MachineUpdate.attentionChanged(count: 0),
      );
      await tester.pumpAndSettle();
      expect(find.text(message), findsOneWidget);
      expect(find.textContaining('unknown'), findsNothing);
      expect(find.textContaining('Private diagnostic'), findsNothing);
      await tester.tap(find.text('Refresh'));
      await tester.pumpAndSettle();
      expect(
        tester
            .widget<TextButton>(
              find.widgetWithText(TextButton, 'Test saved action…'),
            )
            .onPressed,
        isNull,
      );
      expect(bridge.testCalls, 1);
      bridge.recorded = 'passed';
      bridge.machineUpdates.add(
        const api.MachineUpdate.attentionChanged(count: 0),
      );
      await tester.pumpAndSettle();
      expect(find.textContaining('Done'), findsOneWidget);
      expect(find.text(message), findsNothing);
      expect(bridge.testCalls, 1);
    },
  );

  testWidgets('settings dropdown marks only the selected option', (tester) async {
    String? selected;
    await pump(tester, Scaffold(body: PhoneSettingsDropdown<String>(
      initialValue: 'one',
      decoration: const InputDecoration(labelText: 'Choice'),
      items: const [
        DropdownMenuItem(value: 'one', child: Text('First')),
        DropdownMenuItem(value: 'two', child: Text('Second')),
        DropdownMenuItem(value: 'missing', enabled: false, child: Text('Unavailable')),
      ],
      onChanged: (value) => selected = value,
    )));
    await tester.tap(find.text('First'));
    await tester.pumpAndSettle();
    expect(tester.widget<ListTile>(find.widgetWithText(ListTile, 'First')).selected, isTrue);
    expect(tester.widget<ListTile>(find.widgetWithText(ListTile, 'Second')).selected, isFalse);
    expect(tester.widget<ListTile>(find.widgetWithText(ListTile, 'Unavailable')).enabled, isFalse);
    await tester.tap(find.text('Second'));
    await tester.pumpAndSettle();
    expect(selected, 'two');
  });

  testWidgets('skills preview is read before the chosen source is installed', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..skillPreviews = jsonEncode([
        {
          'name': 'review',
          'description': 'Review changes',
          'has_scripts': true,
          'files': [
            {'path': 'SKILL.md', 'bytes': 20},
          ],
          'total_files': 1,
          'instructions': 'Review carefully',
        },
      ]);
    await pump(tester, SkillsPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.text('Install'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('From folder…'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), '/skills/review');
    await tester.pump();
    await tester.tap(find.text('Preview'));
    await tester.pumpAndSettle();
    expect(bridge.previewSource, '/skills/review');
    expect(bridge.installedSkills, isEmpty);
    await tester.enterText(find.byType(TextField), '/different');
    await tester.pump();
    expect(bridge.installedSkills, isEmpty);
    await tester.tap(find.text('Preview'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Install globally'));
    await tester.pumpAndSettle();
    expect(jsonDecode(bridge.installedSkills.single), {
      'source': '/different',
      'name': 'review',
      'scope': 'personal',
      'project_directory_id': null,
    });
  });

  testWidgets(
    'instruction bundle installs exact text and failed saves retain the draft',
    (tester) async {
      final bridge = FakeBridge()..settingsSaveFails = true;
      await pump(tester, ExtensionsMcpPage(bridge: bridge, machineId: 'desk'));
      await tester.tap(find.text('+ Add extension'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Add instruction bundle'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextFormField).at(0), 'Review');
      await tester.enterText(find.byType(TextFormField).at(1), '1.2.3');
      await tester.enterText(
        find.byType(TextFormField).at(2),
        'Review 日本語\nexactly',
      );
      await tester.tap(find.text('Install'));
      await tester.pumpAndSettle();
      expect(
        find.text("Couldn't save the instructions. Try again."),
        findsOneWidget,
      );
      expect(find.textContaining('Save failed'), findsNothing);
      expect(bridge.installedExtensions, isEmpty);
      expect(find.text('Review'), findsOneWidget);
      expect(find.text('1.2.3'), findsOneWidget);
      expect(find.text('Review 日本語\nexactly'), findsOneWidget);
      bridge.settingsSaveFails = false;
      await tester.tap(find.text('Install'));
      await tester.pumpAndSettle();
      final bundle = jsonDecode(bridge.installedExtensions.single)['bundle'];
      expect(bundle['text'], 'Review 日本語\nexactly');
      expect(bundle['kind'], 'instructions');
    },
  );

  testWidgets(
    'remote MCP server saves a definition without enabling or grants',
    (tester) async {
      final bridge = FakeBridge();
      await pump(tester, ExtensionsMcpPage(bridge: bridge, machineId: 'desk'));
      await tester.tap(find.text('+ Add server'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextFormField).at(0), 'Docs');
      await tester.enterText(
        find.byType(TextFormField).at(1),
        'https://example.test/mcp',
      );
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      final request = jsonDecode(bridge.savedMcpServers.single);
      expect(request['expected_revision'], isNull);
      expect(request['definition']['transport'], {
        'kind': 'streamable_http',
        'endpoint': 'https://example.test/mcp',
        'bearer': null,
      });
      expect(request.containsKey('enabled'), isFalse);
      expect(request.containsKey('granted_tools'), isFalse);
    },
  );

  testWidgets('pool creation saves the configured name and slug', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pump(tester, PoolsModelsPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.text('+ New pool'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextFormField).at(0), 'Main pool');
    await tester.enterText(find.byType(TextFormField).at(1), 'main');
    await tester.tap(find.text('Save pool'));
    await tester.pumpAndSettle();
    final request = jsonDecode(bridge.savedPools.single);
    expect(request['expected_revision'], 0);
    expect(request['draft']['label'], 'Main pool');
    expect(request['draft']['slug'], 'main');
  });

  testWidgets('connector service cards open real protected setup fields', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pump(tester, ConnectorsPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.text('Telegram'));
    await tester.pumpAndSettle();
    expect(find.text('Protected bot token'), findsOneWidget);
    expect(find.text('Kanto bot'), findsOneWidget);
    expect(find.text('Save connection'), findsOneWidget);
    final token = find.widgetWithText(TextFormField, 'Protected bot token');
    expect(tester.widget<TextFormField>(token).builder, isNotNull);
    expect(
      find.descendant(
        of: token,
        matching: find.byWidgetPredicate(
          (w) => w is TextField && w.obscureText,
        ),
      ),
      findsOneWidget,
    );
    expect(bridge.savedConnectors, isEmpty);
  });

  testWidgets(
    'new schedule opens machine-owned task, timing and limits fields',
    (tester) async {
      await pump(
        tester,
        SchedulesPage(bridge: FakeBridge(), machineId: 'desk'),
      );
      expect(
        find.text('Runs that need confirmation wait for approval.'),
        findsNothing,
      );
      expect(find.text('How schedules run'), findsNothing);
      await tester.tap(find.text('New schedule'));
      await tester.pumpAndSettle();
      expect(find.byType(ScheduleCreatePage), findsOneWidget);
      expect(find.text('Approval'), findsNothing);
      expect(find.text('Prompt'), findsOneWidget);
      expect(find.text('Bot identity'), findsOneWidget);
      await tester.scrollUntilVisible(
        find.text('Save schedule'),
        500,
        scrollable: find
            .descendant(
              of: find.byType(ScheduleCreatePage),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      expect(find.text('Access'), findsOneWidget);
      expect(find.text('Model attempts'), findsOneWidget);
      expect(find.text('Save paused'), findsOneWidget);
      final paused = find.descendant(
        of: find.widgetWithText(ListTile, 'Save paused'),
        matching: find.byType(Switch),
      );
      expect(tester.widget<Switch>(paused).value, isTrue);
      final pausedTarget = find.ancestor(
        of: paused,
        matching: find.byType(PhoneSettingsSwitch),
      );
      await tester.ensureVisible(pausedTarget);
      await tester.pump();
      await tester.tap(pausedTarget);
      await tester.pumpAndSettle();
      expect(tester.widget<Switch>(paused).value, isFalse);
      expect(find.byType(PhoneSettingsDetail), findsOneWidget);
      await tester.ensureVisible(find.text('Save schedule'));
      await tester.pumpAndSettle();
      if (autoUpdateGoldenFiles) {
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/capture_schedule_no_approval.png'),
        );
      }
      final access = find.byType(PhoneSettingsDropdown<api.AccessOption>);
      await tester.ensureVisible(access);
      await tester.pump();
      final selected = find.descendant(
        of: access,
        matching: find.text('Workspace write'),
      );
      expect(selected, findsOneWidget);
      await tester.tap(access);
      await tester.pumpAndSettle();
      final picker = tester.widget<PhoneSettingsDropdown<api.AccessOption>>(access);
      expect(picker.items.map((item) => item.value!.choice), api.AccessChoice.values);
      expect(find.widgetWithText(ListTile, 'Read only'), findsOneWidget);
      expect(
        tester.widget<ListTile>(find.widgetWithText(ListTile, 'Workspace write')).selected,
        isTrue,
      );
      if (autoUpdateGoldenFiles) {
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/capture_schedule_access.png'),
        );
      }
      await tester.tap(find.text('Auto-review'));
      await tester.pumpAndSettle();
      expect(find.descendant(of: access, matching: find.text('Auto-review')),
          findsOneWidget);
    },
  );
}
