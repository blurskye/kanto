import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/color_tokens.dart';
import 'package:kanto/src/composer/advanced_model_settings_page.dart';
import 'package:kanto/src/composer/choice_page.dart';
import 'package:kanto/src/composer/composer_sheet.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/settings_screen.dart';

import 'support/fake_bridge.dart';

FakeBridge _bridge([FakeBridge? fake]) {
  final bridge = fake ?? FakeBridge();
  bridge.agentChoices = const [
    api.AgentChoice(
      id: 'main',
      name: 'Main',
      isMainAgent: true,
      isSubagent: false,
      defaultEffort: 'low',
      defaultEffortLabel: 'Low',
    ),
  ];
  bridge.modelChoices = const [
    api.ProviderModels(
      providerId: 'openai',
      accountId: 'a1',
      accountLabel: 'openai',
      ready: true,
      catalogRevision: 9,
      models: [
        api.ModelChoice(
          protocol: api.PhoneModelProtocol.openAiResponses,
          supportsForcedToolChoice: false,
          speedVariants: [],
          id: 'gpt-5',
          label: 'GPT-5',
          efforts: [
            api.EffortOption(key: 'low', label: 'Low'),
            api.EffortOption(key: 'high', label: 'High'),
          ],
          notice: null,
        ),
        api.ModelChoice(
          protocol: api.PhoneModelProtocol.openAiResponses,
          supportsForcedToolChoice: false,
          speedVariants: [],
          id: 'mini',
          label: 'Mini',
          efforts: [],
          notice: null,
        ),
      ],
    ),
  ];
  bridge.runtime = const api.ChatRuntime(
    agentId: 'main',
    providerId: 'openai',
    modelId: 'gpt-5',
    effort: 'low',
    access: api.AccessChoice.workspaceWrite,
  );
  return bridge;
}

class _FlakyChoices extends FakeBridge {
  final firstCatalogRead = Completer<List<api.ProviderModels>>();
  bool waitForCatalog = false;
  int modelReads = 0;
  int runtimeReads = 0;
  int writes = 0;

  @override
  Future<List<api.ProviderModels>> modelMenu(String machineId) async {
    if (++modelReads == 1 && waitForCatalog) return firstCatalogRead.future;
    return super.modelMenu(machineId);
  }

  @override
  Future<api.ChatRuntime?> chatRuntime(String machineId, int chatId) async {
    if (++runtimeReads == 2) throw StateError('Private refresh detail');
    return super.chatRuntime(machineId, chatId);
  }

  @override
  Future<void> saveChatRuntime(
    String machineId,
    int chatId, {
    required String agentId,
    required String providerId,
    required String modelId,
    required String effort,
    api.PhoneModelSelection? modelSelection,
  }) async {
    if (++writes == 1) throw StateError('Private write detail');
    await super.saveChatRuntime(
      machineId,
      chatId,
      agentId: agentId,
      providerId: providerId,
      modelId: modelId,
      effort: effort,
      modelSelection: modelSelection,
    );
  }
}

class _PartialUpload extends FakeBridge {
  final attempted = <String>[];

  @override
  Future<api.AttachmentInfo> uploadAttachment(
    String machineId,
    int chatId,
    String name,
    String contentType,
    List<int> bytes,
  ) async {
    attempted.add(name);
    if (attempted.length == 2) {
      throw StateError('Private attachment detail');
    }
    return super.uploadAttachment(machineId, chatId, name, contentType, bytes);
  }
}

Future<void> _openSheet(WidgetTester tester, FakeBridge bridge) async {
  tester.view.physicalSize = const Size(390, 844);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: Builder(
          builder: (context) => TextButton(
            onPressed: () => showComposerSheet(
              context,
              bridge: bridge,
              machineId: 'm1',
              chatId: 3,
              onAttached: (_) {},
              speed: 'default',
              onSpeed: (_) {},
            ),
            child: const Text('open'),
          ),
        ),
      ),
    ),
  );
  await tester.tap(find.text('open'));
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('only the selected choice has a selected background', (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ChoicePage<String>(
            title: 'Effort',
            failureText: "Couldn't change effort.",
            items: const [
              ChoiceItem(value: 'default', label: 'Use agent default'),
              ChoiceItem(value: 'high', label: 'High'),
            ],
            selected: 'high',
            onPick: (_) async {},
            onBack: () {},
          ),
        ),
      ),
    );
    Material row(String name) => tester.widget<Material>(
      find.ancestor(of: find.text(name), matching: find.byType(Material)).first,
    );
    final element = tester.element(find.text('High'));
    expect(row('High').color, KantoColors.of(element).selected);
    expect(row('Use agent default').color, Colors.transparent);
  });

  for (final (error, message) in [
    (StateError('Machine changed'), 'Machine changed.'),
    (StateError('Shortcut page changed'), 'Shortcut page changed.'),
    ('The draft changed. Reopen the chat.', 'The draft changed. Reopen the chat.'),
  ]) {
    testWidgets('choice shows one stale action toast: $message', (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: ChoicePage<String>(
              title: 'Agent',
              failureText: "Couldn't change the agent. Try again.",
              items: const [ChoiceItem(value: 'main', label: 'Main')],
              selected: null,
              onPick: (_) async => throw error,
              onBack: () {},
            ),
          ),
        ),
      );
      await tester.tap(find.text('Main'));
      await tester.pumpAndSettle();
      expect(find.text(message), findsOneWidget);
      expect(find.textContaining('StateError'), findsNothing);
      expect(find.text("Couldn't change the agent. Try again."), findsNothing);
      await tester.pump(const Duration(seconds: 4));
      expect(find.text(message), findsNothing);
    });
  }

  testWidgets('the sheet shows the chat runtime', (tester) async {
    await _openSheet(tester, _bridge());
    expect(find.text('Workspace write'), findsOneWidget);
    expect(find.text('Main'), findsOneWidget);
    expect(find.text('GPT-5'), findsOneWidget);
    expect(find.text('Low'), findsOneWidget);
  });

  testWidgets('Advanced opens for the inherited catalog model', (tester) async {
    final bridge = _bridge();
    expect(bridge.runtime?.modelSelection, isNull);
    await _openSheet(tester, bridge);
    final advanced = find.text('Advanced model settings');
    await tester.ensureVisible(advanced);
    await tester.tap(advanced);
    await tester.pumpAndSettle();
    final page = tester.widget<AdvancedModelSettingsPage>(
      find.byType(AdvancedModelSettingsPage),
    );
    expect(
      page.model,
      const api.PhoneModelSelection_Direct(
        providerId: 'openai',
        accountId: 'a1',
        modelId: 'gpt-5',
        protocol: api.PhoneModelProtocol.openAiResponses,
      ),
    );
    expect(page.chatId, 3);
  });

  testWidgets(
    'a model pick saves the model, keeps the effort and drops the pool',
    (tester) async {
      final bridge = _bridge();
      await _openSheet(tester, bridge);
      await tester.tap(find.text('Model'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Mini'));
      await tester.pumpAndSettle();
      expect(bridge.runtimeSaves.single, (
        agentId: 'main',
        modelId: 'mini',
        effort: 'low',
        modelChanged: true,
      ));
    },
  );

  testWidgets(
    'model filtering keeps the exact provider and returns after save',
    (tester) async {
      final bridge = _bridge();
      bridge.modelChoices = [
        ...bridge.modelChoices,
        api.ProviderModels(
          providerId: 'other',
          accountId: 'a2',
          accountLabel: 'Other account',
          ready: true,
          models: bridge.modelChoices.single.models,
        ),
      ];
      await _openSheet(tester, bridge);
      await tester.tap(find.text('Model'));
      await tester.pumpAndSettle();
      expect(find.text('Mini'), findsNWidgets(2));
      expect(find.text('openai'), findsNothing);
      await tester.tap(find.byTooltip('other'));
      await tester.pumpAndSettle();
      expect(find.text('Mini'), findsOneWidget);
      await tester.enterText(find.byType(TextField), 'Mini');
      await tester.pumpAndSettle();
      expect(find.text('GPT-5'), findsNothing);
      await tester.tap(find.widgetWithText(TextButton, 'Mini'));
      await tester.pumpAndSettle();
      expect(bridge.runtime?.providerId, 'other');
      expect(bridge.runtime?.modelId, 'mini');
      expect(find.text('Access'), findsOneWidget);
    },
  );

  testWidgets('choices stay visible while a failed catalog read retries', (
    tester,
  ) async {
    final bridge = _FlakyChoices()..waitForCatalog = true;
    _bridge(bridge);
    await _openSheet(tester, bridge);
    bridge.firstCatalogRead.completeError(StateError('Private catalog detail'));
    await tester.pump();
    expect(bridge.modelReads, 1);
    expect(find.text('Main'), findsOneWidget);
    expect(find.textContaining('Private catalog detail'), findsNothing);
    expect(find.text("Couldn't change the model. Try again."), findsNothing);

    await tester.pump(const Duration(milliseconds: 500));
    expect(bridge.modelReads, 2);
    expect(find.text('Main'), findsOneWidget);
    expect(find.text('GPT-5'), findsOneWidget);
  });

  testWidgets('a refused choice keeps the picker; a failed readback is quiet', (
    tester,
  ) async {
    final bridge = _FlakyChoices();
    _bridge(bridge);
    await _openSheet(tester, bridge);
    await tester.tap(find.text('Model'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'Mini');
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(TextButton, 'Mini'));
    await tester.pumpAndSettle();

    expect(bridge.writes, 1);
    expect(bridge.runtimeSaves, isEmpty);
    expect(find.text("Couldn't change the model. Try again."), findsOneWidget);
    expect(find.textContaining('Private write detail'), findsNothing);
    expect(
      tester.widget<EditableText>(find.byType(EditableText)).controller.text,
      'Mini',
    );

    await tester.tap(find.widgetWithText(TextButton, 'Mini'));
    await tester.pumpAndSettle();
    expect(bridge.writes, 2);
    expect(bridge.runtimeSaves.single.modelId, 'mini');
    expect(bridge.runtimeReads, 2);
    expect(find.text('Access'), findsOneWidget);
    expect(find.text('Mini'), findsOneWidget);
    expect(find.text("Couldn't change the model. Try again."), findsNothing);
    expect(find.textContaining('Private refresh detail'), findsNothing);

    await tester.pump(const Duration(milliseconds: 500));
    expect(bridge.runtimeReads, 3);
    expect(find.text('Mini'), findsOneWidget);
    expect(bridge.writes, 2);
  });

  testWidgets('a failed upload leaves the first attachment in the draft', (
    tester,
  ) async {
    final bridge = _PartialUpload();
    final attached = <api.AttachmentInfo>[];
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ComposerSheet(
            bridge: _bridge(bridge),
            machineId: 'm1',
            chatId: 3,
            onAttached: attached.add,
            speed: 'default',
            onSpeed: (_) {},
            pickFiles: (_) async => [
              for (final name in ['first.json', 'second.json'])
                (name: name, read: () async => <int>[65]),
            ],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Files'));
    await tester.pumpAndSettle();

    expect(attached.single.name, 'first.json');
    expect(bridge.attempted, ['first.json', 'second.json']);
    expect(
      find.text("Couldn't add the file. Choose it again."),
      findsOneWidget,
    );
    expect(find.textContaining('Private attachment detail'), findsNothing);
    expect(find.text('Files'), findsOneWidget);
  });

  testWidgets('an effort pick saves the effort and keeps the model', (
    tester,
  ) async {
    final bridge = _bridge();
    await _openSheet(tester, bridge);
    await tester.tap(find.text('Effort'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('High'));
    await tester.pumpAndSettle();
    expect(bridge.runtimeSaves.single, (
      agentId: 'main',
      modelId: 'gpt-5',
      effort: 'high',
      modelChanged: false,
    ));
  });

  testWidgets('access labels save the choice and update the summary', (
    tester,
  ) async {
    final bridge = _bridge();
    await _openSheet(tester, bridge);
    await tester.tap(find.text('Access'));
    await tester.pumpAndSettle();
    final page = tester.widget<ChoicePage<api.AccessChoice>>(
      find.byType(ChoicePage<api.AccessChoice>),
    );
    expect(page.items.map((item) => item.value), api.AccessChoice.values);
    for (final option in bridge.accessOptions) {
      expect(find.text(option.title), findsOneWidget);
      final detail = option.choice == api.AccessChoice.workspaceWrite
          ? 'Edits and runs commands in the project.'
          : option.hint;
      expect(find.text(detail), findsOneWidget);
    }
    await tester.tap(find.text('Full access'));
    await tester.pumpAndSettle();
    expect(bridge.accessSaves, [api.AccessChoice.fullAccess]);
    expect(find.text('Full access'), findsOneWidget);
  });

  testWidgets('the settings landing lists the sections and opens a row', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(
        home: SettingsScreen(bridge: FakeBridge(), machineId: 'machine-a'),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Data & maintenance'), findsOneWidget);
    await tester.tap(find.text('Keyboard shortcuts'));
    await tester.pumpAndSettle();
    expect(find.text('Search keybindings'), findsOneWidget);
    expect(find.text('Add keybinding'), findsOneWidget);
    expect(find.text('All commands'), findsOneWidget);
  });
}
