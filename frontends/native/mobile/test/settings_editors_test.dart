import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/settings/phone_settings_dropdown.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/agent_editor_page.dart';
import 'package:kanto/src/settings/agents_page.dart';
import 'package:kanto/src/settings/phone_preferences.dart';
import 'package:kanto/src/settings/context_memory_page.dart';
import 'package:kanto/src/settings/media_voice_page.dart';
import 'package:kanto/src/settings/settings_widgets.dart';

import 'support/fake_bridge.dart';

Future<void> pump(WidgetTester tester, Widget page) async {
  tester.view.physicalSize = const Size(390, 844);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(MaterialApp(home: page));
  await tester.pumpAndSettle();
}

class _AgentReadBridge extends FakeBridge {
  int listReads = 0;
  int menuReads = 0;
  int ruleReads = 0;

  @override
  Future<List<api.AgentRow>> agentRows(String machineId) async {
    if (++listReads == 1) throw StateError('private agent list');
    return super.agentRows(machineId);
  }

  @override
  Future<List<api.ProviderModels>> modelMenu(String machineId) async {
    if (++menuReads == 1) throw StateError('private model list');
    return super.modelMenu(machineId);
  }

  @override
  Future<List<api.ToolRuleRow>> toolRules(String machineId) async {
    if (++ruleReads == 1) throw StateError('private tool list');
    return super.toolRules(machineId);
  }
}

class _ContextReadBridge extends FakeBridge {
  int fileReads = 0;

  @override
  Future<String> memoryFile(String machineId) async {
    if (++fileReads == 1) throw StateError('private memory file');
    return 'Saved memory text';
  }
}

class _MediaReadBridge extends FakeBridge {
  int reads = 0;
  bool rejectRead = false;

  @override
  Future<api.MediaPreferences> loadMediaPreferences(String machineId) async {
    reads++;
    if (rejectRead) throw StateError('private media read');
    return super.loadMediaPreferences(machineId);
  }
}

void main() {
  testWidgets('partial media choices retry quietly and keep the saved pin', (
    tester,
  ) async {
    final bridge = _MediaReadBridge()
      ..rejectRead = true
      ..mediaPreferences = const api.MediaPreferences(
        revision: 9,
        selections: ['route-1', '', '', '', ''],
        partial: true,
        allowProviderUpload: false,
        allowMicrophone: false,
        captureLimitSeconds: 60,
        autoplaySpeech: false,
        choices: [
          api.MediaModelChoice(
            kind: 0,
            label: 'Other model',
            value: 'route-2',
            available: false,
            reason: 'private reason',
          ),
        ],
      );
    await pump(tester, MediaVoicePage(bridge: bridge, machineId: 'm'));
    expect(find.textContaining('private media read'), findsNothing);
    bridge.rejectRead = false;
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(find.text('Saved model'), findsOneWidget);
    expect(find.textContaining('could not be loaded'), findsNothing);
    await tester.tap(find.byType(PhoneSettingsDropdown<String>).first);
    await tester.pumpAndSettle();
    expect(find.text('Other model'), findsOneWidget);
    expect(find.textContaining('private reason'), findsNothing);
    bridge.mediaPreferences = const api.MediaPreferences(
      revision: 9,
      selections: ['route-1', '', '', '', ''],
      partial: false,
      allowProviderUpload: false,
      allowMicrophone: false,
      captureLimitSeconds: 60,
      autoplaySpeech: false,
      choices: [
        api.MediaModelChoice(
          kind: 0,
          label: 'Pinned model',
          value: 'route-1',
          available: true,
        ),
      ],
    );
    Navigator.of(tester.element(find.text('Other model'))).pop();
    await tester.pumpAndSettle();
    await tester.pump(const Duration(seconds: 2));
    await tester.pumpAndSettle();
    expect(bridge.reads, 3);
    expect(
      tester
          .widget<PhoneSettingsDropdown<String>>(
            find.byType(PhoneSettingsDropdown<String>).first,
          )
          .initialValue,
      'route-1',
    );
  });

  testWidgets(
    'a missing memory file retries while other settings stay visible',
    (tester) async {
      final bridge = _ContextReadBridge();
      await pump(tester, ContextMemoryPage(bridge: bridge, machineId: 'm'));
      expect(bridge.fileReads, 1);
      expect(find.text('For every agent'), findsOneWidget);
      expect(find.byType(Switch), findsOneWidget);
      expect(find.textContaining('private memory file'), findsNothing);
      await tester.pump(const Duration(seconds: 1));
      await tester.pumpAndSettle();
      expect(bridge.fileReads, 2);
      expect(find.text('Saved memory text'), findsOneWidget);
    },
  );

  testWidgets(
    'agent list and optional lookups recover without touching the draft',
    (tester) async {
      final bridge = _AgentReadBridge()
        ..agentEditor = const api.AgentEditor(
          modelReadiness: api.AgentModelReadiness.notSelected,
          revision: 3,
          id: '',
          name: '',
          main: false,
          subagent: true,
          description: '',
          provider: 'stored-provider',
          model: 'Saved model',
          thinking: 'high',
          instructions: '',
          icon: 'agent',
          tools: ['custom_tool'],
        );
      await pump(tester, AgentsPage(bridge: bridge, machineId: 'm'));
      expect(find.textContaining('private'), findsNothing);
      await tester.pump(const Duration(seconds: 1));
      expect(bridge.listReads, 2);
      await tester.tap(find.text('New agent'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField).first, 'Keep this draft');
      await tester.ensureVisible(find.text('Model'));
      await tester.tap(find.text('Model'));
      await tester.pumpAndSettle();
      expect(find.text('Saved model'), findsOneWidget);
      expect(find.textContaining('Unavailable'), findsNothing);
      expect(find.textContaining('private'), findsNothing);
      await tester.pump(const Duration(seconds: 1));
      await tester.pumpAndSettle();
      expect((bridge.menuReads, bridge.ruleReads), (2, 2));
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      final saved = bridge.agentEdits.single;
      expect(
        (saved.name, saved.provider, saved.model, saved.thinking),
        ('Keep this draft', 'stored-provider', 'Saved model', 'high'),
      );
      expect(saved.tools, ['custom_tool']);
    },
  );

  testWidgets('common instructions save exact text and revision', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..instructions = const api.InstructionsView(
        revision: 7,
        text: 'Short answers.',
      );
    await pump(tester, ContextMemoryPage(bridge: bridge, machineId: 'm'));
    await tester.tap(find.text('For every agent'));
    await tester.pumpAndSettle();
    await tester.enterText(
      find.byType(TextField).last,
      '  Keep whitespace.\n雪\n',
    );
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.instructions.text, '  Keep whitespace.\n雪\n');
    expect(bridge.instructions.revision, 8);
    expect(find.byType(BottomSheet), findsNothing);
  });

  testWidgets('instruction conflict keeps the draft in the sheet', (
    tester,
  ) async {
    final bridge = FakeBridge()..failInstructions = true;
    await pump(tester, ContextMemoryPage(bridge: bridge, machineId: 'm'));
    await tester.tap(find.text('For every agent'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).last, 'Keep my draft');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text('Keep my draft'), findsOneWidget);
    expect(find.text("Couldn't save. Try again."), findsOneWidget);
    expect(find.textContaining('These settings changed.'), findsNothing);
    expect(find.byType(BottomSheet), findsOneWidget);
    expect(bridge.instructions.text, isEmpty);
  });

  testWidgets('memory file editor saves against the text it opened', (
    tester,
  ) async {
    final bridge = FakeBridge()..memoryFileValue = 'Before';
    await pump(tester, ContextMemoryPage(bridge: bridge, machineId: 'm'));
    await tester.tap(find.text('Edit'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).last, 'After\n');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.memoryFileValue, 'After\n');
    expect(find.byType(BottomSheet), findsNothing);
  });

  testWidgets('new agent editor saves independent roles and instructions', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pump(tester, AgentEditorPage(bridge: bridge, machineId: 'm', id: ''));
    await tester.enterText(find.byType(TextField).first, 'Reviewer');
    await tester.tap(find.byType(Switch).first);
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('Instructions'));
    await tester.tap(find.text('Instructions'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'Report bugs first.');
    bridge.failAgentSave = true;
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text('Report bugs first.'), findsOneWidget);
    expect(find.byType(PhoneSettingsToast), findsOneWidget);
    expect(find.text("Couldn't save. Try again."), findsOneWidget);
    expect(find.textContaining('These settings changed.'), findsNothing);
    bridge.failAgentSave = false;
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    final saved = bridge.agentEdits.single;
    expect(saved.name, 'Reviewer');
    expect(saved.main, isTrue);
    expect(saved.subagent, isTrue);
    expect(saved.instructions, 'Report bugs first.');
    expect(saved.revision, 1);
  });

  testWidgets('cancel keeps an edited agent until discard is confirmed', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pump(tester, AgentEditorPage(bridge: bridge, machineId: 'm', id: ''));
    await tester.enterText(find.byType(TextField).first, 'Keep this agent');
    await tester.pump();
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(find.text('Discard your changes?'), findsOneWidget);
    await tester.tap(find.text('Keep editing'));
    await tester.pumpAndSettle();
    expect(find.text('Keep this agent'), findsNWidgets(2));
    expect(bridge.agentEdits, isEmpty);
    expect(tester.takeException(), isNull);
  });

  testWidgets('agent tool selection preserves unknown tool names and avatar', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..agentEditor = const api.AgentEditor(
        modelReadiness: api.AgentModelReadiness.notSelected,
        revision: 3,
        id: 'reviewer',
        name: 'Reviewer',
        main: false,
        subagent: true,
        description: '',
        provider: '',
        model: '',
        thinking: '',
        instructions: '',
        icon: 'agent',
        tools: ['custom_tool'],
      );
    await pump(
      tester,
      AgentEditorPage(bridge: bridge, machineId: 'm', id: 'reviewer'),
    );
    await tester.ensureVisible(find.text('Tools'));
    await tester.tap(find.text('Tools'));
    await tester.pumpAndSettle();
    expect(find.text('custom_tool'), findsOneWidget);
    await tester.tap(find.text('Sections'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).first, 'Reviewer 2');
    await tester.pump();
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.agentEdits.single.name, 'Reviewer 2');
    expect(bridge.agentEdits.single.tools, ['custom_tool']);
    expect(bridge.agentEdits.single.icon, 'agent');
  });

  testWidgets(
    'duplicate and delete rejection leave the edited profile in place',
    (tester) async {
      final bridge = FakeBridge()
        ..agentEditor = const api.AgentEditor(
          modelReadiness: api.AgentModelReadiness.notSelected,
          revision: 3,
          id: 'reviewer',
          name: 'Reviewer',
          main: false,
          subagent: true,
          description: '',
          provider: '',
          model: '',
          thinking: '',
          instructions: '',
          icon: 'agent',
        );
      await pump(
        tester,
        AgentEditorPage(bridge: bridge, machineId: 'm', id: 'reviewer'),
      );
      await tester.enterText(find.byType(TextField).first, 'My draft');
      await tester.pumpAndSettle();
      bridge.failAgentSave = true;
      for (final action in ['Duplicate', 'Delete']) {
        await tester.ensureVisible(find.text('More actions'));
        await tester.tap(find.text('More actions'));
        await tester.pumpAndSettle();
        await tester.tap(find.text(action));
        await tester.pumpAndSettle();
        if (action == 'Delete') {
          await tester.tap(find.text('Delete'));
          await tester.pumpAndSettle();
        }
        expect(find.byType(PhoneSettingsToast), findsOneWidget);
        expect(
          find.text("Couldn't save. Try again."),
          findsOneWidget,
        );
        expect(find.textContaining('These settings changed.'), findsNothing);
        expect(find.text('My draft'), findsWidgets);
      }
      expect(bridge.duplicatedAgents, isEmpty);
      expect(bridge.agentEdits, isEmpty);
      bridge.failAgentSave = false;
      await tester.ensureVisible(find.text('More actions'));
      await tester.tap(find.text('More actions'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Duplicate'));
      await tester.pumpAndSettle();
      expect(bridge.duplicatedAgents.single, ('m', 'reviewer', 3));
    },
  );

  testWidgets('memory controls validate the budget and keep a failed draft', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pump(tester, ContextMemoryPage(bridge: bridge, machineId: 'm'));
    await tester.tap(find.byType(Switch));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), '12');
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.memorySaves, isEmpty);
    expect(find.textContaining('between 256 and 8192'), findsOneWidget);
    await tester.enterText(find.byType(TextField), '2048');
    bridge.failMemorySave = true;
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text('2048'), findsOneWidget);
    expect(tester.widget<Switch>(find.byType(Switch)).value, isTrue);
    expect(find.text("Couldn't save. Try again."), findsOneWidget);
    expect(find.textContaining('These settings changed.'), findsNothing);
    expect(bridge.memorySaves, isEmpty);
    bridge.failMemorySave = false;
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.memorySaves.single.mode, 'direct');
    expect(bridge.memorySaves.single.budgetTokens, 2048);
    expect(bridge.memorySaves.single.revision, 1);
  });

  testWidgets('memory controls are clean after a save whose read-back fails', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pump(tester, ContextMemoryPage(bridge: bridge, machineId: 'm'));
    await tester.tap(find.byType(Switch));
    await tester.pumpAndSettle();
    bridge.failMemoryRead = true;
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.memorySaves.single.mode, 'direct');
    expect(find.text('Save'), findsNothing);
    expect(find.textContaining("Couldn't"), findsNothing);
  });

  testWidgets('media model and privacy edits save the observed revision', (
    tester,
  ) async {
    final bridge = _MediaReadBridge()
      ..mediaPreferences = const api.MediaPreferences(
        revision: 9,
        selections: ['', '', '', '', ''],
        partial: false,
        allowProviderUpload: false,
        allowMicrophone: false,
        captureLimitSeconds: 60,
        autoplaySpeech: false,
        choices: [
          api.MediaModelChoice(
            kind: 0,
            label: 'Image model · Work',
            value: 'route-1',
            available: true,
          ),
        ],
      );
    await pump(tester, MediaVoicePage(bridge: bridge, machineId: 'm'));
    await tester.tap(find.byType(PhoneSettingsDropdown<String>).first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Image model · Work').last);
    await tester.pumpAndSettle();
    await tester.dragUntilVisible(
      find.text('Send media to the provider'),
      find.byType(ListView),
      const Offset(0, -150),
    );
    await tester.ensureVisible(find.byType(Switch).first);
    await tester.pumpAndSettle();
    await tester.tap(find.byType(Switch).first);
    await tester.pumpAndSettle();
    for (final label in ['Use the microphone', 'Play speech automatically']) {
      await tester.dragUntilVisible(
        find.text(label),
        find.byType(ListView),
        const Offset(0, -100),
      );
      final toggle = find.descendant(
        of: find.widgetWithText(SettingsSwitchRow, label),
        matching: find.byType(Switch),
      );
      await tester.ensureVisible(toggle);
      await tester.tap(toggle);
      await tester.pumpAndSettle();
    }
    final limit = find.widgetWithText(TextField, 'Recording limit (seconds)');
    await tester.ensureVisible(limit);
    await tester.enterText(limit, '120');
    FocusManager.instance.primaryFocus?.unfocus();
    await tester.dragUntilVisible(
      find.text('Save'),
      find.byType(ListView),
      const Offset(0, -150),
    );
    await tester.ensureVisible(find.text('Save'));
    bridge.failMediaSave = true;
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.mediaSaves, isEmpty);
    expect(find.textContaining('These settings changed.'), findsNothing);
    expect(
      find.text("Couldn't save the media settings. Try again."),
      findsOneWidget,
    );
    expect(find.byType(PhoneSettingsToast), findsOneWidget);
    bridge
      ..failMediaSave = false
      ..rejectRead = true;
    await tester.ensureVisible(find.text('Save'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    final saved = bridge.mediaSaves.single;
    expect(saved.revision, 9);
    expect(saved.selections, ['route-1', '', '', '', '']);
    expect(saved.allowProviderUpload, isTrue);
    expect(saved.allowMicrophone, isTrue);
    expect(saved.captureLimitSeconds, 120);
    expect(saved.autoplaySpeech, isTrue);
    expect(find.byType(PhoneSettingsToast), findsNothing);
    expect(find.text('Save'), findsNothing);
    bridge.rejectRead = false;
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(bridge.mediaSaves, hasLength(1));
    expect(find.byType(PhoneSettingsToast), findsNothing);
    expect(tester.takeException(), isNull);
  });
}
