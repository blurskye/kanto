import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/about_page.dart';
import 'package:kanto/src/settings/access_devices_page.dart';
import 'package:kanto/src/settings/agent_editor_page.dart';
import 'package:kanto/src/settings/agents_page.dart';
import 'package:kanto/src/settings/connected_machines_page.dart';
import 'package:kanto/src/settings/appearance_page.dart';
import 'package:kanto/src/settings/notification_delivery.dart';
import 'package:kanto/src/settings/notifications_page.dart';
import 'package:kanto/src/settings/chat_input_page.dart';
import 'package:kanto/src/settings/context_memory_page.dart';
import 'package:kanto/src/settings/skills_page.dart';
import 'package:kanto/src/settings/connectors_page.dart';
import 'package:kanto/src/settings/general_profile_page.dart';
import 'package:kanto/src/settings/extensions_mcp_page.dart';
import 'package:kanto/src/settings/saved_memories_page.dart';
import 'package:kanto/src/settings/phone_preferences.dart';
import 'package:kanto/src/settings/pools_models_page.dart';
import 'package:kanto/src/settings/provider_accounts_page.dart';
import 'package:kanto/src/settings/tools_permissions_page.dart';
import 'package:kanto/src/settings/phone_settings_detail.dart';
import 'package:kanto/src/settings/media_voice_page.dart';
import 'package:kanto/src/settings/model_overrides_page.dart';
import 'package:kanto/src/settings/network_proxies_page.dart';
import 'package:kanto/src/settings/quota_usage_page.dart';
import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';
import 'support/golden_fonts.dart';

// Settings pages the web's phone shots are compared with, on the same 390x844 DPR 1 surface.
const _phone = Size(390, 844);
const _desk = [
  api.MachineSummary(id: 'desk', label: 'Desk', isDefault: true),
];
const _machineA = [
  api.MachineSummary(id: 'machine-a', label: 'Desk', isDefault: true),
];

Future<void> _surface(
  WidgetTester tester,
  Brightness brightness,
  Widget home,
) async {
  tester.view.physicalSize = _phone;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  final theme = kantoTheme(brightness);
  await tester.pumpWidget(
    MaterialApp(debugShowCheckedModeBanner: false, theme: theme, home: home),
  );
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 400));
}

void main() {
  setUpAll(loadPhoneFonts);

  for (final brightness in Brightness.values) {
    final mode = brightness.name;
    testWidgets('phone_skill_install ($mode)', (tester) async {
      final bridge = FakeBridge()
        ..skillPreviews = jsonEncode([
          {
            'name': 'code-review',
            'description': 'Review a change before it ships.',
            'has_scripts': false,
            'files': [
              {'path': 'SKILL.md', 'bytes': 3482},
              {'path': 'references/checklist.md', 'bytes': 1820},
            ],
            'total_files': 2,
            'instructions':
                '# Code review\n\nRead the diff and call out correctness, safety and missing tests.\n\nKeep comments small and concrete.',
          },
        ]);
      final preferences = PhonePreferences(bridge);
      await preferences.load();
      await _surface(
        tester,
        brightness,
        PhonePreferencesScope(
          preferences: preferences,
          child: SkillsPage(bridge: bridge, machineId: 'machine-a'),
        ),
      );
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
      expect(find.text('Install globally'), findsOneWidget);
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_skill_install_$mode.png'),
      );
    });
    testWidgets('phone_chat_input_links ($mode)', (tester) async {
      final bridge = FakeBridge()..devicePreferencesSaveFails = true;
      final preferences = PhonePreferences(bridge);
      await preferences.load();
      tester.view.physicalSize = _phone;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(
        PhonePreferencesScope(
          preferences: preferences,
          child: MaterialApp(
            debugShowCheckedModeBanner: false,
            theme: kantoTheme(brightness),
            home: GeneralProfilePage(
              bridge: bridge,
              machineId: 'machine-a',
              onOpenConnectedMachines: () {},
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('More settings'));
      await tester.pumpAndSettle();
      await tester.ensureVisible(find.text('Chat & input'));
      await tester.tap(find.text('Chat & input'));
      await tester.pumpAndSettle();
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_chat_input_links_$mode.png'),
      );
      await tester.tap(find.text('Enter'));
      await tester.pumpAndSettle();
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_chat_input_action_$mode.png'),
      );
      await tester.tap(find.byTooltip('Back to settings'));
      await tester.pumpAndSettle();
      expect(find.byType(ChatInputPage), findsNothing);
      expect(find.text('Chat & input'), findsOneWidget);
    });
    testWidgets('s03-notifications-action ($mode)', (tester) async {
      final bridge = FakeBridge()..devicePreferencesSaveFails = true;
      final preferences = PhonePreferences(bridge);
      await preferences.load();
      final delivery = NotificationDelivery(bridge, preferences)
        ..permission = 'granted';
      addTearDown(delivery.dispose);
      await _surface(
        tester,
        brightness,
        PhonePreferencesScope(
          preferences: preferences,
          child: NotificationDeliveryScope(
            delivery: delivery,
            child: const NotificationsPage(),
          ),
        ),
      );
      await tester.tap(find.text('Run finished'));
      await tester.pumpAndSettle();
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/s03-notifications-action-$mode.png'),
      );
    });
    if (brightness == Brightness.dark) {
      testWidgets('appearance keeps the background after a rejected image', (
        tester,
      ) async {
        final bridge = FakeBridge();
        bridge.devicePreferencesValue = bridge.devicePreferencesValue.copyWith(
          background:
              'data:image/png;base64,'
              'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=',
        );
        final preferences = PhonePreferences(bridge);
        await preferences.load();
        await _surface(
          tester,
          brightness,
          PhonePreferencesScope(
            preferences: preferences,
            child: AppearancePage(
              bridge: bridge,
              pickImage: () async => Uint8List(4 * 1024 * 1024 + 1),
            ),
          ),
        );
        final replace = find.text('Replace image or GIF');
        await tester.scrollUntilVisible(
          replace.hitTestable(),
          300,
          scrollable: find.byType(Scrollable).first,
        );
        await Scrollable.ensureVisible(
          tester.element(find.text('Chat background')),
          alignment: .1,
        );
        await tester.pumpAndSettle();
        await tester.tap(replace);
        await tester.pumpAndSettle();
        final image = find.byType(Image).first;
        await tester.runAsync(() async {
          await precacheImage(
            tester.widget<Image>(image).image,
            tester.element(image),
          ).timeout(const Duration(seconds: 5));
        });
        await tester.pumpAndSettle();
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_appearance_image_action_dark.png'),
        );
      });
    }
    testWidgets('phone pool routing controls and list label ($mode)', (
      tester,
    ) async {
      final bridge = FakeBridge(machines: _machineA)
        ..poolsValue = [
          api.PoolRow(
            id: 'pool-1',
            label: 'Work models',
            routing: 'Most quota left',
            paused: false,
            retired: false,
            members: 2,
          ),
        ];
      await _surface(
        tester,
        brightness,
        PoolsModelsPage(bridge: bridge, machineId: 'machine-a'),
      );
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_pool_routing_$mode.png'),
      );
      await tester.tap(find.text('+ New pool'));
      await tester.pumpAndSettle();
      await Scrollable.ensureVisible(
        tester.element(find.text('Pick accounts by')),
        alignment: .1,
      );
      await tester.pumpAndSettle();
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_pool_editor_$mode.png'),
      );
    });
    testWidgets('phone provider rejection keeps the connection form ($mode)', (
      tester,
    ) async {
      final bridge = FakeBridge(machines: _machineA)
        ..accountsPageValue = api.AccountsPage(
          accounts: [
            api.ProviderAccountRow(
              providerId: 'openai',
              providerLabel: 'OpenAI',
              accountId: 'work',
              label: 'Work key',
              statusLine: 'Private status',
              enabled: true,
              revision: 1,
              canChange: true,
              pauseLabel: 'Pause',
            ),
          ],
        )
        ..apiKeyProvidersValue = [
          api.ProviderChoice(id: 'openai', label: 'OpenAI'),
        ]
        ..accountActionError = 'Private rejection';
      await _surface(
        tester,
        brightness,
        ProviderAccountsPage(bridge: bridge, machineId: 'machine-a'),
      );
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_provider_account_$mode.png'),
      );
      await tester.tap(find.text('Add connection'));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.widgetWithText(TextField, 'API credential'),
        'test-key',
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('Save connection'));
      await tester.pumpAndSettle();
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_provider_action_$mode.png'),
      );
    });
    testWidgets('phone memory and instruction save feedback ($mode)', (
      tester,
    ) async {
      final bridge = FakeBridge(machines: _desk)
        ..failMemorySave = true
        ..failInstructions = true;
      await _surface(
        tester,
        brightness,
        ContextMemoryPage(bridge: bridge, machineId: 'desk'),
      );
      await tester.tap(find.byType(Switch));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_memory_action_$mode.png'),
      );
      await tester.tap(find.text('Discard'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('For every agent'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField).last, 'Keep answers short');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_instructions_action_$mode.png'),
      );
    });
    for (final (file, build) in <(String, Widget Function(FakeBridge))>[
      (
        's01-app',
        (bridge) => GeneralProfilePage(
          bridge: bridge,
          machineId: 'desk',
          onOpenConnectedMachines: () {},
        ),
      ),
      ('s19-machines', (bridge) => ConnectedMachinesPage(bridge: bridge)),
      (
        's20-devices',
        (bridge) => AccessDevicesPage(bridge: bridge, machineId: 'desk'),
      ),
    ]) {
      testWidgets('$file ($mode)', (tester) async {
        final bridge = FakeBridge(
          machines: const [
            api.MachineSummary(
              id: 'desk',
              label: 'Desk computer',
              isDefault: true,
            ),
            api.MachineSummary(
              id: 'lab',
              label: 'Research VPS',
              isDefault: false,
            ),
          ],
        );
        if (file == 's19-machines') {
          bridge.pairedDevicesValue = [
            api.DeviceRow(id: 'phone-1', name: 'Work phone', enabled: true),
          ];
        }
        final preferences = PhonePreferences(bridge);
        addTearDown(preferences.dispose);
        await preferences.load();
        await _surface(
          tester,
          brightness,
          PhonePreferencesScope(preferences: preferences, child: build(bridge)),
        );
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/$file-$mode.png'),
        );
      });
    }
    if (brightness == Brightness.dark) {
      testWidgets('phone agents and rejected draft', (tester) async {
        final bridge = FakeBridge(machines: _desk)
          ..agentsValue = [
            api.AgentRow(
              modelReadiness: api.AgentModelReadiness.notSelected,
              id: 'reviewer',
              name: 'Reviewer',
              role: 'Subagent',
              description: 'Reviews changes',
              modelLine: '',
              icon: 'agent',
            ),
          ]
          ..failAgentSave = true;
        await _surface(
          tester,
          brightness,
          AgentsPage(bridge: bridge, machineId: 'desk'),
        );
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_agents_dark.png'),
        );
        await tester.tap(find.text('New agent'));
        await tester.pumpAndSettle();
        await tester.enterText(find.byType(TextField).first, 'New reviewer');
        await tester.tap(find.text('Save'));
        await tester.pumpAndSettle();
        expect(find.byType(AgentEditorPage), findsOneWidget);
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_agent_action_dark.png'),
        );
      });

      testWidgets('phone saved agent model without a label', (tester) async {
        final bridge = FakeBridge()
          ..agentEditor = const api.AgentEditor(
            modelReadiness: api.AgentModelReadiness.notSelected,
            revision: 1,
            id: 'reviewer',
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
        await _surface(
          tester,
          brightness,
          AgentEditorPage(bridge: bridge, machineId: 'desk', id: 'reviewer'),
        );
        await tester.tap(find.text('Model'));
        await tester.pumpAndSettle();
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_agent_saved_model_dark.png'),
        );
      });

      testWidgets('phone saved memories and rejected edit', (tester) async {
        final bridge =
            FakeBridge(
                groups: const [
                  api.ProjectGroup(
                    projectId: 1,
                    title: 'Work',
                    chats: [
                      api.ChatSummary(
                        id: 7,
                        title: 'Project notes',
                        botIds: [],
                      ),
                    ],
                  ),
                ],
              )
              ..memoriesPage = api.SavedMemoriesPage(
                records: [
                  api.SavedMemoryRow(
                    id: 'one',
                    version: BigInt.one,
                    pinned: false,
                    when: '',
                    title: 'Keep answers short',
                    folder: '',
                    kind: 'Preference',
                    scope: 'This project',
                    content: 'Lead with the main point.',
                    sources: ['Project notes'],
                    updatedAt: '',
                  ),
                ],
                more: false,
              )
              ..savedMemoryError = 'private memory marker';
        await _surface(
          tester,
          brightness,
          SavedMemoriesPage(bridge: bridge, machineId: 'desk'),
        );
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_saved_memories_dark.png'),
        );
        await tester.tap(find.text('Keep answers short'));
        await tester.pumpAndSettle();
        await tester.enterText(
          find.byType(TextField).at(1),
          'Lead with the answer.',
        );
        await tester.pump();
        await tester.ensureVisible(find.text('Save'));
        await tester.tap(find.text('Save'));
        await tester.pumpAndSettle();
        expect(
          find.text("Couldn't save. Try again."),
          findsOneWidget,
        );
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_saved_memory_action_dark.png'),
        );
      });

      testWidgets('phone rejected shared settings form', (tester) async {
        final bridge = FakeBridge(machines: _desk)..settingsSaveFails = true;
        await _surface(
          tester,
          brightness,
          ExtensionsMcpPage(bridge: bridge, machineId: 'desk'),
        );
        await tester.tap(find.text('+ Add extension'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Add instruction bundle'));
        await tester.pumpAndSettle();
        await tester.enterText(find.byType(TextFormField).first, 'Review');
        await tester.tap(find.text('Install'));
        await tester.pumpAndSettle();
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_settings_form_action_dark.png'),
        );
      });

      testWidgets('phone unconfirmed update recovery', (tester) async {
        final bridge = FakeBridge()
          ..updateSettingsValue =
              '{"revision":7,"daemon":{"version":"0.1.0"},"update_support":{"state":"installation_owner","policy":"review"}}'
          ..updateCheckValue =
              '{"state":"available","checked_at":"2026-11-03","candidate":{"version":"0.1.1"},"candidate_id":"candidate-one"}'
          ..updateApplyFails = true;
        await _surface(
          tester,
          brightness,
          AboutUpdatesPage(bridge: bridge, machineId: 'desk'),
        );
        for (final action in [
          'Check for updates',
          'Review',
          'Update server',
          'Cancel',
        ]) {
          final button = find.byWidgetPredicate(
            (widget) => widget is ButtonStyleButton &&
                widget.child is Text && (widget.child as Text).data == action,
          );
          expect(button, findsOneWidget);
          await tester.tap(button);
          await tester.pumpAndSettle();
        }
        expect(bridge.updateChecks, [7]);
        expect(bridge.updatePreviews, [(7, 'candidate-one')]);
        expect(bridge.updateApplies, hasLength(1));
        expect(find.text("The last update wasn't confirmed"), findsOneWidget);
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_update_recovery_dark.png'),
        );
      });

      testWidgets('phone provider tool refresh lock', (tester) async {
        final bridge = FakeBridge(machines: _desk)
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
        await _surface(
          tester,
          brightness,
          ToolsPermissionsPage(bridge: bridge, machineId: 'desk'),
        );
        await tester.tap(
          find.descendant(
            of: find.widgetWithText(PhoneSettingsTile, 'Web search'),
            matching: find.byType(Switch),
          ),
        );
        await tester.pumpAndSettle();
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_provider_tool_action_dark.png'),
        );
      });

      testWidgets('phone proxy password validation', (tester) async {
        await _surface(
          tester,
          brightness,
          NetworkProxiesPage(bridge: FakeBridge(machines: _desk), machineId: 'desk'),
        );
        await tester.tap(find.text('Add proxy'));
        await tester.pumpAndSettle();
        await tester.enterText(find.byType(TextFormField).at(0), 'Office');
        await tester.enterText(
          find.byType(TextFormField).at(1),
          'https://proxy.example.com',
        );
        await tester.enterText(find.byType(TextFormField).at(2), 'alice');
        FocusManager.instance.primaryFocus?.unfocus();
        await tester.tap(find.text('Done'));
        await tester.pumpAndSettle();
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_proxy_password_dark.png'),
        );
      });

      testWidgets('phone partial media choices', (tester) async {
        final bridge = FakeBridge(machines: _desk)
          ..mediaPreferences = const api.MediaPreferences(
            revision: 1,
            selections: ['route', '', '', '', ''],
            choices: [],
            partial: true,
            allowProviderUpload: false,
            allowMicrophone: false,
            captureLimitSeconds: 60,
            autoplaySpeech: false,
          );
        await _surface(
          tester,
          brightness,
          MediaVoicePage(bridge: bridge, machineId: 'desk'),
        );
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_media_choices_dark.png'),
        );
      });

      testWidgets('phone truncated usage has no diagnostic paragraph', (
        tester,
      ) async {
        final bridge = FakeBridge(machines: _desk)
          ..usageSummaryValue = const api.UsageSummary(
            requests: 12,
            succeeded: 10,
            failed: 2,
            inputTokens: 1000,
            outputTokens: null,
            costs: ['USD 0.42'],
            truncated: true,
            providers: [
              api.UsageProviderTotal(
                id: 'openai',
                label: 'OpenAI',
                requests: 12,
                tokens: null,
                costs: [api.UsageCost(currency: 'USD', millionths: 420000)],
              ),
            ],
            buckets: [
              api.UsageBucket(
                startsAt: 1793650000,
                inputTokens: 1000,
                costs: [api.UsageCost(currency: 'USD', millionths: 420000)],
              ),
            ],
          );
        await _surface(
          tester,
          brightness,
          QuotaUsagePage(bridge: bridge, machineId: 'desk'),
        );
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_usage_quiet_dark.png'),
        );
      });

      testWidgets('phone rejected Codemode keeps the sheet', (tester) async {
        final bridge = FakeBridge(machines: _desk)
          ..editorSaveFails = true
          ..modelChoices = const [
            api.ProviderModels(
              providerId: 'OpenAI',
              accountId: 'work',
              accountLabel: 'OpenAI',
              ready: true,
              models: [
                api.ModelChoice(
                  protocol: api.PhoneModelProtocol.openAiResponses,
                  supportsForcedToolChoice: false,
                  id: 'model',
                  label: 'GPT-6 Astra',
                  efforts: [],
                  speedVariants: [],
                ),
              ],
            ),
          ];
        await _surface(
          tester,
          brightness,
          ModelOverridesPage(bridge: bridge, machineId: 'desk'),
        );
        await tester.tap(find.text('All models'));
        await tester.pumpAndSettle();
        await tester.tap(find.byType(DropdownButtonFormField<String>).last);
        await tester.pumpAndSettle();
        await tester.tap(find.text('Off').last);
        await tester.pumpAndSettle();
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_codemode_action_dark.png'),
        );
      });

      testWidgets('settings tool rules add a rule', (tester) async {
        final bridge = FakeBridge(machines: _desk)
          ..toolRuleChoicesValue = const [
            api.ToolRuleChoice(
              tool: 'mcp:library:search',
              label: 'MCP Library · Search',
            ),
            api.ToolRuleChoice(
              tool: 'extension:notes:read',
              label: 'Notes · Read',
            ),
          ];
        await _surface(
          tester,
          brightness,
          ToolsPermissionsPage(bridge: bridge, machineId: 'desk'),
        );
        expect(find.text('No rules'), findsOneWidget);
        await tester.tap(find.text('Choose a tool'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Notes · Read').last);
        await tester.pumpAndSettle();
        await tester.tap(find.text('Add rule'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Done'));
        await tester.pumpAndSettle();
        expect(bridge.toolRuleChanges.single.tool, 'extension:notes:read');
        expect(find.text('No rules'), findsNothing);
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/settings_tool_rules_dark.png'),
        );
      });

      testWidgets('phone rejected tool rule keeps the sheet', (tester) async {
        final bridge = FakeBridge(machines: _desk)
          ..toolRulesValue = [
            api.ToolRuleRow(
              tool: 'exec_command',
              enabled: true,
              granted: false,
              rule: api.PhoneRule.allow,
            ),
          ]
          ..toolRuleError = 'Private rule rejection';
        await _surface(
          tester,
          brightness,
          ToolsPermissionsPage(bridge: bridge, machineId: 'desk'),
        );
        await tester.tap(find.text('Run commands'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Done'));
        await tester.pumpAndSettle();
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/phone_tool_rule_action_dark.png'),
        );
      });
    }
    final pages = <(String, Widget Function(FakeBridge))>[
      (
        'phone_add_remote_machine',
        (bridge) => GeneralProfilePage(
          bridge: bridge,
          machineId: 'machine-a',
          onOpenConnectedMachines: () {},
        ),
      ),
      (
        'phone_licences',
        (bridge) => AboutUpdatesPage(bridge: bridge, machineId: 'machine-a'),
      ),
      (
        'phone_pool_list',
        (bridge) => PoolsModelsPage(bridge: bridge, machineId: 'machine-a'),
      ),
      (
        'settings_providers',
        (bridge) =>
            ProviderAccountsPage(bridge: bridge, machineId: 'machine-a'),
      ),
      (
        'settings_tools',
        (bridge) =>
            ToolsPermissionsPage(bridge: bridge, machineId: 'machine-a'),
      ),
      (
        'settings_connectors',
        (bridge) => ConnectorsPage(bridge: bridge, machineId: 'machine-a'),
      ),
    ];
    for (final (file, build) in pages) {
      testWidgets('$file ($mode)', (tester) async {
        final bridge = file == 'settings_tools'
            ? (FakeBridge(
                  machines: const [
                    api.MachineSummary(
                      id: 'machine-a',
                      label: 'Desk',
                      isDefault: true,
                    ),
                  ],
                )
                ..toolRulesValue = [
                  for (final tool in [
                    'exec_command',
                    'apply_patch',
                    'web_search',
                    'browser',
                    'subagent',
                    'todo',
                  ])
                    api.ToolRuleRow(
                      tool: tool,
                      enabled: true,
                      granted: true,
                      rule: tool == 'web_search'
                          ? api.PhoneRule.block
                          : api.PhoneRule.allow,
                    ),
                ])
            : FakeBridge(machines: _machineA);
        final preferences = PhonePreferences(bridge);
        await preferences.load();
        await _surface(
          tester,
          brightness,
          PhonePreferencesScope(preferences: preferences, child: build(bridge)),
        );
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/${file}_$mode.png'),
        );
      });
    }
  }
}
