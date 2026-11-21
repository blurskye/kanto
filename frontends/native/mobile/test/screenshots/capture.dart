// Opt-in export, not a golden comparison and deliberately not named *_test.dart.
// From the mobile directory: flutter test test/screenshots/capture.dart
// PNGs are written to build/screenshots (390x844 logical pixels at DPR 2).
import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/chat/chat_screen.dart';
import 'package:kanto/src/chat/pending_sends.dart';
import 'package:kanto/src/chats/chats_screen.dart';
import 'package:kanto/src/composer/advanced_model_settings_page.dart';
import 'package:kanto/src/dashboard/dashboard_screen.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/phone_preferences.dart';
import 'package:kanto/src/settings/phone_settings_dropdown.dart';
import 'package:kanto/src/settings/settings_screen.dart';
import 'package:kanto/src/settings/settings_widgets.dart';
import 'package:kanto/src/theme.dart';
import 'package:kanto/src/workspace/workspace_panel.dart';

import '../phone_tools_test.dart' show ToolsBridge, terminalCells;
import '../support/chat_activity_fixture.dart';
import '../advanced_model_settings_test.dart' show AccountDefaultsFixture;
import '../browser_test.dart' show BrowserBridge, historyView;
import '../browser_profiles_test.dart' show BrowserProfilesFixture;
import '../machine_details_test.dart' show MachineDetailsFixture;
import '../support/fake_bridge.dart';
import '../support/retry_fixture.dart';

const _brightness = bool.fromEnvironment('LIGHT_CAPTURE')
    ? Brightness.light
    : Brightness.dark;

const _machines = [
  api.MachineSummary(id: 'a', label: 'desync', isDefault: true),
  api.MachineSummary(id: 'b', label: 'Research VPS', isDefault: false),
];

// Keep the reference names; the remaining phone settings follow them.
const _settings = [
  ('s01-app', 'General'),
  ('s02-appearance', 'Appearance'),
  ('s03-notifications', 'Notifications'),
  ('s04-shortcuts', 'Keyboard shortcuts'),
  ('s05-quota-usage', 'Quota & usage'),
  ('s06-providers', 'Providers & accounts'),
  ('s07-pools-models', 'Pools & models'),
  ('s08-model-overrides', 'Model overrides'),
  ('s10-agents', 'Agents'),
  ('s11-memory', 'Context & memory'),
  ('s12-media-voice', 'Media & voice'),
  ('s13-tools', 'Tools & permissions'),
  ('s15-editor-terminal', 'Editor & terminal'),
  ('s16-extensions', 'Extensions & MCP'),
  ('s17-connectors', 'Connectors'),
  ('s18-hooks', 'Hooks'),
  ('s19-machines', 'Connected machines'),
  ('s20-secrets', 'Secrets'),
  ('s21-network-proxies', 'Network & proxies'),
  ('s22-storage', 'Storage & data'),
  ('s23-backup-import', 'Import & export'),
  ('s24-about-updates', 'About & updates'),
  ('s25-skills', 'Skills'),
  ('s26-schedules', 'Schedules'),
  ('s27-access-devices', 'Access & devices'),
  ('s28-diagnostics', 'Diagnostics'),
];

Future<void> _loadFonts() async {
  for (final (family, path) in [
    ('Phone Sans', 'assets/fonts/Inter-Regular.ttf'),
    ('Phone Mono', 'assets/fonts/JetBrainsMono-Regular.ttf'),
    ('MaterialIcons', 'test/fonts/MaterialIcons-Regular.otf'),
  ]) {
    final loader = FontLoader(family);
    loader.addFont(
      Future.value(ByteData.sublistView(await File(path).readAsBytes())),
    );
    await loader.load();
  }
}

Future<void> _surface(
  WidgetTester tester,
  GlobalKey boundary,
  PhonePreferences preferences,
  Widget home, {
  Brightness brightness = _brightness,
}) async {
  await tester.pumpWidget(const SizedBox.shrink());
  final theme = kantoTheme(brightness);
  await tester.pumpWidget(
    RepaintBoundary(
      key: boundary,
      child: PhonePreferencesScope(
        preferences: preferences,
        child: MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: theme,
          home: home,
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

Future<void> _capture(
  WidgetTester tester,
  GlobalKey boundary,
  String name, {
  bool pending = false,
}) async {
  FocusManager.instance.primaryFocus?.unfocus();
  if (pending) {
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 350));
  } else {
    await tester.pumpAndSettle();
  }
  expect(tester.takeException(), isNull, reason: name);
  expect(
    tester.view.physicalSize / tester.view.devicePixelRatio,
    const Size(390, 844),
  );
  final render =
      boundary.currentContext!.findRenderObject()! as RenderRepaintBoundary;
  // Rasterization and file I/O need the real async clock, not the widget clock.
  await tester.runAsync(() async {
    final image = await render.toImage(pixelRatio: 2);
    try {
      expect((image.width, image.height), (780, 1688));
      final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
      expect(bytes, isNotNull);
      final output = File('build/screenshots/$name.png');
      await output.parent.create(recursive: true);
      await output.writeAsBytes(bytes!.buffer.asUint8List());
    } finally {
      image.dispose();
    }
  });
}

Future<void> _openSetting(WidgetTester tester, String label) async {
  await tester.enterText(find.byType(TextField), label);
  await tester.pumpAndSettle();
  await tester.tap(find.widgetWithText(SettingsRow, label));
  await tester.pumpAndSettle();
  expect(find.byType(SettingsScreen).hitTestable(), findsNothing);
}

void main() {
  const shellOnly = bool.fromEnvironment('SHELL_ONLY');
  const shellMachines = [
    api.MachineSummary(id: 'a', label: 'master64', isDefault: true),
  ];
  setUpAll(_loadFonts);

  testWidgets('export all phone screens at DPR 2', (tester) async {
    tester.view.physicalSize = const Size(780, 1688);
    tester.view.devicePixelRatio = 2;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    final boundary = GlobalKey();
    final bridge = FakeBridge(
      machines: shellOnly ? shellMachines : _machines,
      groups: shellOnly
          ? const []
          : const [
              api.ProjectGroup(
                projectId: null,
                title: 'Chats',
                chats: [
                  api.ChatSummary(id: 5, title: 'New chat', botIds: []),
                  api.ChatSummary(
                    id: 4,
                    title: 'Before you change any file, us...',
                    botIds: ['research'],
                    status: api.PhoneRowStatus.question,
                    botStatus: api.PhoneRowStatus.question,
                  ),
                  api.ChatSummary(
                    id: 3,
                    title: 'Prepare Notes Library for Rich...',
                    botIds: ['review'],
                    status: api.PhoneRowStatus.done,
                    botStatus: api.PhoneRowStatus.ask,
                  ),
                  api.ChatSummary(
                    id: 2,
                    title: 'Understanding word_count in ...',
                    botIds: [],
                  ),
                  api.ChatSummary(
                    id: 1,
                    title: 'Add Note Title Length Function',
                    botIds: [],
                  ),
                ],
              ),
            ],
    );
    if (!shellOnly) {
      api.BotInfo bot(String id, String name) => api.BotInfo(
        id: id,
        name: name,
        icon: '',
        avatarSeed: id,
        instructions: '',
        agentId: '',
        provider: '',
        model: '',
        effort: '',
        engine: const api.BotEngine.host(),
        secrets: const [],
        projects: const api.BotProjects.chosen(grants: []),
        askFirst: const [],
        revision: 1,
      );

      bridge.bots = [
        bot('research', 'Research companion'),
        bot('review', 'Notes reviewer'),
      ];
      bridge.latest = const [
        api.LatestWords(chatId: 4, botId: 'research', preview: 'Which sources should I include?'),
        api.LatestWords(chatId: 3, botId: 'review', preview: 'The notes are ready to review.'),
      ];
    }
    final preferences = PhonePreferences(bridge);
    await preferences.load();
    addTearDown(preferences.dispose);

    await _surface(
      tester,
      boundary,
      preferences,
      ChatsScreen(bridge: bridge, pendingSends: PendingSends()),
    );
    if (!shellOnly) await _capture(tester, boundary, '01-chat');
    await tester.tap(find.bySemanticsLabel('Open navigation'));
    await _capture(tester, boundary, '02-nav');
    if (!shellOnly) {
      await tester.tap(find.text('Chats').hitTestable());
      await _capture(tester, boundary, 'p311-chat-statuses');
      await tester.tap(find.text('Bots').hitTestable());
      await _capture(tester, boundary, 'p311-bots-waiting-first');
      bridge.history = const api.ChatHistory(
        nextBefore: null,
        activeRun: null,
        rows: [
          api.ChatRow.user(id: 'm:10', text: 'Check the report.', attachments: [], steered: false),
          api.ChatRow.assistant(id: 'm:11', text: 'Ready to review.', streaming: false, finalAnswer: true),
        ],
      );
      await _surface(tester, boundary, preferences, ChatScreen(
        bridge: bridge,
        machineId: 'a',
        chatId: 4,
        title: 'Review the report',
        pendingSends: PendingSends(),
        openingChat: const api.ChatSummary(
          id: 4, title: 'Review the report', botIds: [], seenThrough: 10, lastMessageId: 11,
        ),
      ));
      await _capture(tester, boundary, 'p311-unread-divider');
      bridge.history = const api.ChatHistory(
        nextBefore: null,
        activeRun: null,
        rows: [
          api.ChatRow.user(id: 'm:10', text: 'Check the report.', attachments: [], steered: false),
          api.ChatRow.retry(id: 'retry', delayMs: 6000, attempt: 2, max: 3),
        ],
      );
      await _surface(tester, boundary, preferences, ChatScreen(
        bridge: bridge, machineId: 'a', chatId: 4, title: 'Review the report',
        pendingSends: PendingSends(),
      ));
      await _capture(tester, boundary, 'p312-retry');

      Future<void> activitySurface(
        FakeBridge fixture, {
        String title = 'Refine the reading experience',
      }) => _surface(tester, boundary, preferences, ChatScreen(
        bridge: fixture, machineId: 'a', chatId: 4, title: title,
        pendingSends: PendingSends(),
      ));
      final activityBridge = FakeBridge(history: activityHistory());
      await activitySurface(activityBridge);
      await _capture(tester, boundary, 'p312-activity-fold');
      await tester.tap(find.text('Worked for 36s · 3 steps'));
      await _capture(tester, boundary, 'p312-activity-open');

      final limitBridge = FakeBridge(history: usageHistory(limitState()))
        ..usageWrite = limitState(queued: true)
        ..usageResume = limitState(resumedAccount: 'Workspace', successor: 'continued');
      await activitySurface(limitBridge, title: 'Draft the release notes');
      await _capture(tester, boundary, 'p312-usage-limit');
      final accounts = find.widgetWithText(OutlinedButton, 'Use another account');
      await tester.tap(accounts);
      await _capture(tester, boundary, 'p312-usage-no-other-account');
      Navigator.of(tester.element(find.text('No other account'))).pop();
      await tester.pumpAndSettle();

      limitBridge.resumeAccounts = [
        const api.PhoneUsageAccount(id: 'workspace', label: 'Workspace'),
      ];
      await tester.tap(find.text('Resume at reset'));
      await tester.pumpAndSettle();
      await tester.tap(accounts);
      await _capture(tester, boundary, 'p312-usage-accounts');
      await tester.tap(find.text('OpenCode · Workspace'));
      await _capture(tester, boundary, 'p312-usage-resumed-account');

      final atReset = FakeBridge(history: usageHistory(limitState(resumedAtReset: true)));
      await activitySurface(atReset, title: 'Draft the release notes');
      await _capture(tester, boundary, 'p312-usage-resumed-reset');

      await activitySurface(FakeBridge(history: failedHistory), title: 'Summarize the week');
      await _capture(tester, boundary, 'p312-failed');
      bridge.history = null;
    }

    final tools = ToolsBridge()
      ..fileName = 'pipeline.py'
      ..source =
          'from dataclasses import dataclass\nfrom statistics import mean\n\n@dataclass\nclass ResearchConfig:\n    window: int = 30\n    min_samples: int = 12\n\ndef summarize(observations, config):\n    samples = observations[-config.window:]\n    if len(samples) < config.min_samples:\n        return None\n    return mean(samples)\n';
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox.shrink());
      await tester.pump();
      await tools.browser.close();
    });
    tools.terminal = api.PhoneTerminalView(
      sessionId: 'terminal',
      nextSequence: BigInt.one,
      rows: [
        [
          ...terminalCells('desync@local', foreground: 0xff73c991),
          ...terminalCells(':~/research-lab\$ '),
        ],
      ],
      cursorVisible: true,
      cursorRow: 0,
      cursorCol: 'desync@local:~/research-lab\$ '.length,
      running: true,
    );
    for (final (file, screen) in [
      ('04-tools-empty', 'list'),
      ('05-tools-sheet', 'sheet'),
      ('06-tool-browser', 'Browser'),
      ('07-tool-terminal', 'Terminal'),
      ('08-tool-editor', 'Editor'),
      ('09-tool-subagents', 'Subagents'),
    ]) {
      await _surface(
        tester,
        boundary,
        preferences,
        WorkspacePanel(
          bridge: shellOnly && screen == 'list' ? bridge : tools,
          machineId: 'a',
          chatId: 1,
        ),
      );
      if (screen == 'sheet') {
        // The sheet lists open tools: open a blank browser tab first.
        await tester.tap(find.text('Browser'));
        await tester.pumpAndSettle();
        tools.browser.add(api.PhoneBrowserUpdate.view(view: tools.browserView));
        await tester.pumpAndSettle();
        await tester.tap(find.byTooltip('Tools, 1 open'));
      } else if (screen != 'list') {
        await tester.tap(find.text(screen));
        await tester.pumpAndSettle();
        if (screen == 'Terminal') {
          await tester.tap(find.text('Open Terminal'));
          await tester.pumpAndSettle();
        } else if (screen == 'Editor') {
          await tester.tap(find.byTooltip('Open file'));
          await tester.pumpAndSettle();
          await tester.tap(find.text('pipeline.py'));
        } else if (screen == 'Browser') {
          // A fresh tab has no known history. Going back to a blank tab is
          // a separate state and may legitimately enable Forward.
          tools.browser.add(
            api.PhoneBrowserUpdate.view(view: tools.browserView),
          );
        }
      }
      if (!shellOnly || screen != 'Subagents') {
        await _capture(tester, boundary, file);
      }
      if (shellOnly && screen == 'Editor') {
        await tester.tap(find.byTooltip('Open file'));
        await _capture(tester, boundary, '08-editor-explorer');
      }
      if (shellOnly && screen == 'Browser') {
        tools.browser.add(
          api.PhoneBrowserUpdate.view(
            view: api.PhoneBrowserView(
              session: BigInt.from(41),
              url: 'https://example.com',
              title: 'Example',
              tabs: const [
                api.PhoneBrowserTab(
                  id: 1,
                  url: 'https://example.com',
                  title: 'Example',
                  active: true,
                ),
              ],
              lease: tools.browserView.lease,
            ),
          ),
        );
        tools.browser.add(
          const api.PhoneBrowserUpdate.frame(
            data:
                'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aH1sAAAAASUVORK5CYII=',
            width: 390,
            height: 640,
          ),
        );
        await _capture(tester, boundary, '06-browser-active');
      }
    }
    await _surface(
      tester,
      boundary,
      preferences,
      DashboardScreen(
        bridge: shellOnly ? bridge : tools,
        machines: shellOnly ? shellMachines : _machines,
      ),
    );
    await _capture(tester, boundary, '10-dashboard');
    if (shellOnly) return;

    await _surface(
      tester,
      boundary,
      preferences,
      SettingsScreen(bridge: bridge, machineId: 'a'),
    );
    await _capture(tester, boundary, 's00-settings-index');
    for (final (file, label) in _settings) {
      await _openSetting(tester, label);
      await _capture(tester, boundary, file);
      if (label == 'Media & voice') {
        final models = find.byType(PhoneSettingsDropdown<String>).first;
        await tester.ensureVisible(models);
        await tester.tap(models);
        await tester.pumpAndSettle();
        final selected = find.byWidgetPredicate(
          (widget) => widget is ListTile && widget.selected,
        );
        expect(selected.hitTestable(), findsOneWidget);
        await _capture(tester, boundary, 's12-media-model-picker');
        await tester.tap(find.text('Close'));
        await tester.pumpAndSettle();
      }
      if (label == 'Skills') {
        bridge.skillPreviews =
            '[{"name":"code-review","description":"Review a change before it ships.","has_scripts":false,"files":[],"total_files":0,"instructions":"Check the diff."}]';
        await tester.tap(find.text('Install'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('From git URL…'));
        await tester.pumpAndSettle();
        await tester.enterText(
          find.byType(TextField),
          'https://github.com/owner/skills.git',
        );
        await tester.pump();
        await tester.tap(find.text('Preview'));
        await tester.pumpAndSettle();
        expect(find.text('Install globally').hitTestable(), findsOneWidget);
        await _capture(tester, boundary, 'p313-install-global');
        await tester.tap(find.text('Install globally'));
        await _capture(tester, boundary, 'p313-installed-global');
      }
      await tester.tap(find.byTooltip(RegExp('^Back( to settings)?\u0024')));
      await tester.pumpAndSettle();
    }
    await _openSetting(tester, 'General');
    final more = find.text('More settings');
    await tester.ensureVisible(more);
    await tester.pump();
    await tester.tap(more);
    await tester.pumpAndSettle();
    await tester.dragUntilVisible(
      find.text('Chat & input'),
      find.byType(ListView),
      const Offset(0, -200),
    );
    await tester.ensureVisible(find.text('Chat & input'));
    await tester.tap(find.text('Chat & input'));
    await _capture(tester, boundary, 's29-chat-input');
    await tester.tap(find.byTooltip(RegExp('^Back( to settings)?\u0024')));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip(RegExp('^Back( to settings)?\u0024')));
    await tester.pumpAndSettle();
    bridge.memorySettingsValue = api.MemorySettingsView(
      revision: 1,
      mode: 'direct',
      modeLabel: 'Main agent',
      modeHelp: '',
      budgetTokens: 2048,
    );
    await _openSetting(tester, 'Context & memory');
    await tester.tap(find.text('Saved memories'));
    await tester.pumpAndSettle();
    expect(find.widgetWithText(AppBar, 'Saved memories'), findsOneWidget);
    await _capture(tester, boundary, 's30-saved-memories');
  });
  if (!shellOnly) {
    const brightness = _brightness;
    {
      testWidgets('export failed-turn states (${brightness.name})', (tester) async {
        final boundary = _followupBoundary(tester);
        final bridge = RetryFixture();
        final preferences = PhonePreferences(bridge);
        await preferences.load();
        addTearDown(preferences.dispose);
        await _surface(tester, boundary, preferences, ChatScreen(
          bridge: bridge,
          machineId: 'machine-1',
          chatId: 7,
          title: 'Project summary',
          pendingSends: PendingSends(),
        ), brightness: brightness);
        bridge.finishWithFailure();
        final retry = find.widgetWithText(OutlinedButton, 'Try again');
        await _capture(tester, boundary, 'uf01-failed-turn-${brightness.name}');
        await tester.tap(retry);
        await _capture(tester, boundary, 'uf01-retry-pending-${brightness.name}');
        bridge.reply.completeError(StateError('capture fixture'));
        await _capture(tester, boundary, 'uf01-retry-error-${brightness.name}');
        bridge.reply = Completer<String>();
        await tester.tap(retry);
        await tester.pump();
        bridge.accept();
        await _capture(tester, boundary, 'uf01-retry-accepted-${brightness.name}');
      });
      testWidgets('export selected machine details (${brightness.name})', (tester) async {
        final boundary = _followupBoundary(tester);
        final bridge = MachineDetailsFixture(machines: _machines);
        final preferences = PhonePreferences(bridge);
        await preferences.load();
        addTearDown(preferences.dispose);
        await _surface(tester, boundary, preferences,
          ChatsScreen(bridge: bridge, pendingSends: PendingSends()),
          brightness: brightness,
        );
        await tester.tap(find.bySemanticsLabel('Open navigation'));
        await tester.pumpAndSettle();
        await tester.tap(find.bySemanticsLabel('Machine: desync'));
        await _capture(tester, boundary, 'uf02-machine-picker-${brightness.name}');
        await tester.tap(find.text('Machine details'));
        await tester.pump();
        // Finish the picker's reverse transition before starting details.
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pump();
        expect(bridge.requests, ['a']);
        bridge.response.completeError(StateError('capture fixture'));
        await _capture(tester, boundary, 'uf02-machine-error-${brightness.name}');
        bridge.response = Completer<api.MachineDetails>();
        await tester.tap(find.text('Try again'));
        await _capture(tester, boundary, 'uf02-machine-pending-${brightness.name}', pending: true);
        bridge.response.complete(const api.MachineDetails(
          machineId: 'a',
          runtimeId: 'runtime-a',
          machineName: 'desync',
          platform: 'linux',
          pairedDeviceCount: 2,
        ));
        await _capture(tester, boundary, 'uf02-machine-details-${brightness.name}');
      });
      testWidgets('export browser profiles (${brightness.name})', (tester) async {
        final boundary = _followupBoundary(tester);
        final bridge = BrowserProfilesFixture();
        final preferences = PhonePreferences(bridge);
        await preferences.load();
        addTearDown(preferences.dispose);
        await _surface(tester, boundary, preferences,
          SettingsScreen(bridge: bridge, machineId: 'a'), brightness: brightness,
        );
        await _openSetting(tester, 'Browser');
        await _capture(tester, boundary, 'uf03-browser-profiles-${brightness.name}');
        await tester.tap(find.byType(PhoneSettingsDropdown<String>));
        await _capture(tester, boundary, 'uf03-agent-profile-${brightness.name}');
        await tester.tap(find.text('Work').last);
        await _capture(tester, boundary, 'uf03-agent-profile-pending-${brightness.name}');
        bridge.reply.completeError(StateError('capture fixture'));
        await _capture(tester, boundary, 'uf03-agent-profile-error-${brightness.name}');
        // The failed choice is the only shot that should contain its error.
        await _surface(
          tester,
          boundary,
          preferences,
          SettingsScreen(bridge: bridge, machineId: 'a'),
        );
        await _openSetting(tester, 'Browser');
        await tester.tap(find.text('Work').first);
        await _capture(tester, boundary, 'uf03-default-profile-${brightness.name}');
        await tester.tap(find.text('Delete').first);
        await _capture(tester, boundary, 'uf03-delete-profile-${brightness.name}');
        await tester.tap(find.text('Cancel').last);
        await tester.pumpAndSettle();
        await tester.tap(find.text('Cancel').last);
        await tester.pumpAndSettle();
        await tester.tap(find.text('Add profile'));
        await _capture(tester, boundary, 'uf03-new-profile-${brightness.name}');
        await tester.enterText(find.byType(TextField).last, 'Research');
        FocusManager.instance.primaryFocus?.unfocus();
        await tester.pumpAndSettle();
        bridge.reply = Completer<void>();
        final save = find.widgetWithText(FilledButton, 'Save');
        await tester.ensureVisible(save);
        await tester.pump();
        await tester.tap(save);
        await _capture(tester, boundary, 'uf03-save-profile-pending-${brightness.name}', pending: true);
        expect(bridge.writes.last['change']['action'], 'create');
        bridge.reply.completeError(StateError('capture fixture'));
        await _capture(tester, boundary, 'uf03-save-profile-error-${brightness.name}');
      });
      testWidgets('export account model defaults (${brightness.name})', (tester) async {
        final boundary = _followupBoundary(tester);
        final bridge = AccountDefaultsFixture();
        final preferences = PhonePreferences(bridge);
        await preferences.load();
        addTearDown(preferences.dispose);
        await _surface(tester, boundary, preferences, Scaffold(
          body: SafeArea(child: SingleChildScrollView(
            padding: const EdgeInsets.all(16),
            child: AdvancedModelSettingsPage(
              bridge: bridge,
              machineId: 'm1',
              chatId: 3,
              model: const api.PhoneModelSelection_Direct(
                providerId: 'openai', accountId: 'a1', modelId: 'gpt-5',
                protocol: api.PhoneModelProtocol.openAiResponses,
              ),
              onBack: () {},
            ),
          )),
        ), brightness: brightness);
        await tester.tap(find.text('Model default'));
        await _capture(tester, boundary, 'uf04-model-inheritance-${brightness.name}');
        await tester.tap(find.text('Account default'));
        await _capture(tester, boundary, 'uf04-account-defaults-${brightness.name}');
        await tester.enterText(find.byKey(const ValueKey('model-setting-0')), '2048');
        await tester.pump();
        await tester.tap(find.text('Save'));
        await _capture(tester, boundary, 'uf04-account-save-pending-${brightness.name}');
        bridge.reply.completeError(StateError('capture fixture'));
        await _capture(tester, boundary, 'uf04-account-save-error-${brightness.name}');
      });
      testWidgets('export remote tab history (${brightness.name})', (tester) async {
        final boundary = _followupBoundary(tester);
        final bridge = BrowserBridge();
        final preferences = PhonePreferences(bridge);
        await preferences.load();
        addTearDown(preferences.dispose);
        addTearDown(() async {
          await tester.pumpWidget(const SizedBox.shrink());
          await bridge.close();
        });
        await _surface(tester, boundary, preferences,
          WorkspacePanel(bridge: bridge, machineId: 'a', chatId: 1),
          brightness: brightness,
        );
        await tester.tap(find.text('Browser'));
        await tester.pumpAndSettle();
        bridge.view = historyView();
        bridge.show();
        await _capture(tester, boundary, 'uf05-history-unknown-${brightness.name}');
        bridge.view = historyView(back: true, forward: false);
        bridge.show();
        await _capture(tester, boundary, 'uf05-history-back-${brightness.name}');
        final pending = Completer<api.PhoneBrowserView>();
        bridge.pendingInput = pending;
        await tester.tap(find.byTooltip('Back'));
        await _capture(tester, boundary, 'uf05-history-pending-${brightness.name}', pending: true);
        pending.complete(historyView(back: false, forward: true));
        await _capture(tester, boundary, 'uf05-history-forward-${brightness.name}');
        bridge.pendingInput = null;
        bridge.refuseActions = true;
        await tester.tap(find.byTooltip('Forward'));
        await _capture(tester, boundary, 'uf05-history-error-${brightness.name}');
      });
    }
  }

}


GlobalKey _followupBoundary(WidgetTester tester) {
  tester.view.physicalSize = const Size(780, 1688);
  tester.view.devicePixelRatio = 2;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  return GlobalKey();
}
