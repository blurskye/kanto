import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:kanto/src/settings/machine_defaults_section.dart';
import 'package:kanto/src/settings/machine_settings_body.dart';
import 'package:kanto/src/settings/phone_settings_detail.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/access_devices_page.dart';
import 'package:kanto/src/settings/appearance_page.dart';
import 'package:kanto/src/settings/chat_input_page.dart';
import 'package:kanto/src/settings/diagnostics_page.dart';
import 'package:kanto/src/settings/general_profile_page.dart';
import 'package:kanto/src/settings/model_overrides_page.dart';
import 'package:kanto/src/settings/schedules_page.dart';
import 'package:kanto/src/settings/skills_page.dart';
import 'package:kanto/src/settings/tools_permissions_page.dart';
import 'package:kanto/src/settings/phone_preferences.dart';
import 'package:kanto/src/settings/settings_screen.dart';
import 'package:kanto/src/settings/settings_widgets.dart';
import 'package:kanto/src/settings/shortcuts_page.dart';

import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';
import 'support/golden_fonts.dart';

Future<void> pumpPhone(
  WidgetTester tester,
  Widget page,
  FakeBridge bridge, {
  ThemeData? theme,
}) async {
  tester.view.physicalSize = const Size(390, 844);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  final preferences = PhonePreferences(bridge);
  await preferences.load();
  await tester.pumpWidget(
    PhonePreferencesScope(
      preferences: preferences,
      child: MaterialApp(
        home: page,
        theme: theme,
        debugShowCheckedModeBanner: !autoUpdateGoldenFiles,
      ),
    ),
  );
  await tester.pumpAndSettle();
}

class _ShortcutBridge extends FakeBridge {
  int reads = 0;
  bool rejectReads = false;
  final writes = <Map<String, dynamic>>[];

  @override
  Future<String> shortcutSettings() async {
    reads++;
    if (rejectReads) throw StateError('private shortcut read');
    return super.shortcutSettings();
  }

  @override
  Future<String> saveShortcutSettings(String overrides) async {
    writes.add(jsonDecode(overrides) as Map<String, dynamic>);
    throw StateError('private shortcut write');
  }
}

class _PreferencesBridge extends FakeBridge {
  int reads = 0;
  int writes = 0;
  bool rejectRead = false;

  @override
  Future<api.DevicePreferences> devicePreferences() async {
    reads++;
    if (rejectRead) throw StateError('raw-read-marker');
    return super.devicePreferences();
  }

  @override
  Future<void> saveDevicePreferences(api.DevicePreferences value) {
    writes++;
    return super.saveDevicePreferences(value);
  }
}

class _DefaultsBridge extends FakeBridge {
  int agentReads = 0;
  int defaultSaves = 0;

  @override
  Future<List<api.AgentChoice>> agents(String machineId) async {
    if (++agentReads == 1) throw StateError('private lookup detail');
    return super.agents(machineId);
  }

  @override
  Future<void> saveMachineDefaults(String machineId, String request) async {
    defaultSaves++;
    await super.saveMachineDefaults(machineId, request);
    defaultsValue = request;
  }
}

void main() {
  group('keyboard shortcuts', () {
    setUpAll(loadPhoneFonts);

    testWidgets(
      'shortcuts recover quietly and show selection commands in Chat',
      (tester) async {
        final bridge = _ShortcutBridge()..rejectReads = true;
        await pumpPhone(
          tester,
          ShortcutsPage(bridge: bridge),
          bridge,
          theme: kantoTheme(Brightness.dark),
        );
        expect(bridge.reads, 1);
        expect(find.textContaining('private shortcut read'), findsNothing);
        expect(find.text('Retry'), findsNothing);
        expect(
          find.text('Device shortcuts have not loaded yet.'),
          findsNothing,
        );
        bridge.rejectReads = false;
        await tester.pump(const Duration(seconds: 1));
        await tester.pumpAndSettle();
        expect(bridge.reads, 2);
        for (final title in [
          'Select model',
          'Select main agent',
          'Select thinking',
        ]) {
          await tester.enterText(find.byType(TextField), title);
          await tester.pumpAndSettle();
          expect(find.widgetWithText(InkWell, title), findsOneWidget);
          expect(find.text('Chat'), findsOneWidget);
          expect(find.text('Runtime'), findsNothing);
        }
      },
    );

    testWidgets('rejected shortcut restores and saves keep the bindings', (
      tester,
    ) async {
      final bridge = _ShortcutBridge();
      final row = bridge.shortcutRows.firstWhere(
        (r) => r['id'] == 'app.chat.new',
      );
      bridge.shortcutOverrides[row['id'] as String] = row['chords'];
      await pumpPhone(
        tester,
        ShortcutsPage(bridge: bridge),
        bridge,
        theme: kantoTheme(Brightness.dark),
      );
      const restoreMessage = "Couldn't restore the shortcuts. Try again.";
      const saveMessage = "Couldn't save the shortcut. Try again.";
      await tester.tap(find.byType(OutlinedButton).last);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Restore defaults'));
      await tester.pumpAndSettle();
      expect(bridge.writes.single, isEmpty);
      expect(find.text(restoreMessage), findsOneWidget);
      if (autoUpdateGoldenFiles) {
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/capture_shortcuts_restore.png'),
        );
      }
      expect(find.textContaining('private shortcut write'), findsNothing);

      await tester.tap(find.text('New chat'));
      await tester.pumpAndSettle();
      expect(find.text(restoreMessage), findsNothing);
      expect(find.text('Ctrl+Shift+O'), findsOneWidget);
      await tester.sendKeyEvent(LogicalKeyboardKey.f8);
      await tester.pump();
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(bridge.writes.last['app.chat.new'].single['key'], 'F8');
      expect(bridge.writes, hasLength(2));
      expect(bridge.shortcutOverrides['app.chat.new'].single['key'], 'o');
      expect(find.byType(AlertDialog), findsOneWidget);
      expect(find.text('F8'), findsOneWidget);
      expect(find.text(saveMessage), findsOneWidget);
      if (autoUpdateGoldenFiles) {
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/capture_shortcuts_save.png'),
        );
      }
      expect(find.textContaining('private shortcut write'), findsNothing);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(find.text(saveMessage), findsNothing);
    });
  });

  testWidgets(
    'both machine pickers recover silently without losing the choice',
    (tester) async {
      final bridge = FakeBridge(
        machines: [
          api.MachineSummary(id: 'desk', label: 'Desk', isDefault: true),
        ],
      )..failPairedReads = 2;
      await pumpPhone(
        tester,
        Scaffold(
          body: MachineSettingsBody(
            bridge: bridge,
            machineId: 'desk',
            onChanged: (_) {},
            child: PhoneSettingsMachinePicker(
              bridge: bridge,
              value: 'desk',
              onChanged: (_) {},
            ),
          ),
        ),
        bridge,
      );
      expect(find.textContaining('load machines'), findsNothing);
      expect(find.textContaining('paired read detail'), findsNothing);
      await tester.pump(const Duration(seconds: 1));
      await tester.pump();
      expect(bridge.pairedReads, 4);
      expect(find.text('Desk'), findsNWidgets(2));
    },
  );

  testWidgets(
    'defaults keep a missing choice and retry a rejected draft explicitly',
    (tester) async {
      final bridge = _DefaultsBridge()
        ..defaultsValue =
            '{"revision":1,"selection":{"agent_id":"saved-agent","provider_id":"p","model_id":"saved-model","thinking_variant":"High","model_selection":{"pool":"exact"}}}'
        ..agentChoices = [
          api.AgentChoice(
            id: 'main',
            name: 'Main',
            isMainAgent: true,
            isSubagent: false,
            defaultEffort: '',
            defaultEffortLabel: '',
          ),
        ]
        ..settingsSaveFails = true;
      await pumpPhone(
        tester,
        Scaffold(
          body: MachineDefaultsSection(bridge: bridge, machineId: 'desk'),
        ),
        bridge,
      );
      final fields = find.byType(DropdownButtonFormField<String>);
      expect(
        tester.widget<DropdownButtonFormField<String>>(fields.first).onChanged,
        isNull,
      );
      expect(find.text('saved-agent'), findsOneWidget);
      expect(find.text('Saved model'), findsOneWidget);
      expect(find.text('saved-model'), findsNothing);
      expect(find.text('High'), findsOneWidget);
      expect(find.textContaining('unavailable'), findsNothing);
      expect(find.textContaining('private lookup detail'), findsNothing);
      await tester.pump(const Duration(seconds: 1));
      await tester.pumpAndSettle();
      expect(bridge.agentReads, 2);
      expect(find.text('saved-agent'), findsOneWidget);

      Future<void> pickMain() async {
        await tester.tap(fields.first);
        await tester.pumpAndSettle();
        await tester.tap(find.text('Main').last);
        await tester.pumpAndSettle();
      }

      await pickMain();
      expect(find.text('Main'), findsOneWidget);
      expect(find.text("Couldn't save. Try again."), findsOneWidget);
      expect(find.byType(PhoneSettingsToast), findsOneWidget);
      expect(bridge.defaultSaves, 1);
      bridge.settingsSaveFails = false;
      await pickMain();
      expect(find.byType(PhoneSettingsToast), findsNothing);
      expect(bridge.defaultSaves, 2);
      expect(
        jsonDecode(bridge.savedDefaults.single)['selection']['model_selection'],
        {'pool': 'exact'},
      );
    },
  );

  testWidgets('preferences keep the last value during a quiet read retry', (
    tester,
  ) async {
    final bridge = _PreferencesBridge();
    final preferences = PhonePreferences(bridge);
    addTearDown(preferences.dispose);
    await preferences.load();
    final original = preferences.value;
    var changes = 0;
    preferences.addListener(() => changes++);
    bridge.rejectRead = true;
    await preferences.load();
    expect(preferences.value, same(original));
    expect(changes, 0);

    bridge.rejectRead = false;
    bridge.devicePreferencesValue = original!.copyWith(showStats: true);
    await tester.pump(const Duration(seconds: 1));
    expect(bridge.reads, 3);
    expect(preferences.value?.showStats, isTrue);
    expect(changes, 1);
  });

  testWidgets('General rolls back a rejected change and shows one toast', (
    tester,
  ) async {
    final bridge = _PreferencesBridge()..devicePreferencesSaveFails = true;
    await pumpPhone(
      tester,
      GeneralProfilePage(
        bridge: bridge,
        machineId: null,
        onOpenConnectedMachines: () {},
      ),
      bridge,
    );
    await tester.tap(find.text('Enter'));
    await tester.pumpAndSettle();

    expect(bridge.writes, 1);
    expect(find.text("Couldn't save. Try again."), findsOneWidget);
    expect(find.byType(PhoneSettingsToast), findsOneWidget);
    expect(find.textContaining("Couldn't save phone settings."), findsNothing);
    final preferences = PhonePreferencesScope.of(
      tester.element(find.byType(GeneralProfilePage)),
    );
    expect(preferences.value?.sendShortcut, api.PhoneSendShortcut.controlEnter);

    bridge.devicePreferencesSaveFails = false;
    await tester.tap(find.text('Enter'));
    await tester.pumpAndSettle();
    expect(find.byType(PhoneSettingsToast), findsNothing);
    expect(
      bridge.devicePreferencesSaves.single.sendShortcut,
      api.PhoneSendShortcut.enter,
    );
  });

  testWidgets('Codemode opens model overrides on the selected machine', (
    tester,
  ) async {
    final bridge = FakeBridge(
      machines: const [
        api.MachineSummary(id: 'one', label: 'One', isDefault: true),
        api.MachineSummary(id: 'two', label: 'Two', isDefault: false),
      ],
    );
    await pumpPhone(
      tester,
      ToolsPermissionsPage(bridge: bridge, machineId: 'one'),
      bridge,
    );
    await tester.tap(find.text('One'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Two').last);
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('Codemode per model'));
    await tester.tap(find.text('Codemode per model'));
    await tester.pumpAndSettle();
    final page = tester.widget<ModelOverridesPage>(
      find.byType(ModelOverridesPage),
    );
    expect(page.bridge, same(bridge));
    expect(page.machineId, 'two');
    expect(find.text('All models'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets(
    'appearance fits seven accent targets across and keeps their actions',
    (tester) async {
      final bridge = FakeBridge();
      await pumpPhone(tester, AppearancePage(bridge: bridge), bridge);
      final first = find.byTooltip('Theme accent');
      final last = find.byTooltip('Accent #10b981');
      final custom = find.byTooltip('Custom accent color');
      await tester.ensureVisible(custom);
      expect(tester.getTopLeft(first).dy, tester.getTopLeft(last).dy);
      expect(tester.getTopLeft(custom).dy - tester.getTopLeft(first).dy, 47.5);
      expect(tester.getCenter(last).dx, 330);
      expect(tester.getSize(last), const Size(44, 44));
      await tester.tap(last);
      await tester.pumpAndSettle();
      expect(
        PhonePreferencesScope.of(tester.element(last)).value!.accent,
        0x10b981,
      );
    },
  );

  testWidgets('appearance diff choices save the existing setting', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pumpPhone(tester, AppearancePage(bridge: bridge), bridge);
    await tester.ensureVisible(find.text('Colorblind'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Colorblind'));
    await tester.pumpAndSettle();
    expect(
      PhonePreferencesScope.of(
        tester.element(find.text('Colorblind')),
      ).value!.diffColors,
      1,
    );
  });

  testWidgets('index search keeps its query when returning from a page', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pumpPhone(tester, SettingsScreen(bridge: bridge), bridge);
    expect(find.text('General'), findsOneWidget);
    expect(find.text('Chat & input'), findsNothing);
    await tester.enterText(find.byType(TextField), 'appearance');
    await tester.pumpAndSettle();
    expect(find.text('General'), findsNothing);
    await tester.tap(find.text('Appearance'));
    await tester.pumpAndSettle();
    expect(find.text('Color scheme'), findsOneWidget);
    await tester.tap(find.byTooltip('Back to settings'));
    await tester.pumpAndSettle();
    expect(
      tester.widget<TextField>(find.byType(TextField)).controller?.text ??
          tester
              .state<EditableTextState>(find.byType(EditableText))
              .textEditingValue
              .text,
      'appearance',
    );
    expect(find.text('Appearance'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('General keeps the Chat & input page reachable', (tester) async {
    final bridge = FakeBridge();
    await pumpPhone(tester, SettingsScreen(bridge: bridge), bridge);
    await tester.tap(find.text('General'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('More settings'));
    await tester.pumpAndSettle();
    await tester.dragUntilVisible(
      find.text('Chat & input'),
      find.byType(ListView),
      const Offset(0, -200),
    );
    await tester.ensureVisible(find.text('Chat & input'));
    await tester.tap(find.text('Chat & input'));
    await tester.pumpAndSettle();
    expect(find.byType(ChatInputPage), findsOneWidget);
    expect(find.text('Send with'), findsOneWidget);
    expect(find.text('Expand received reasoning'), findsNothing);
    expect(tester.takeException(), isNull);
  });

  testWidgets('existing machine and tool settings remain reachable', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pumpPhone(tester, SettingsScreen(bridge: bridge), bridge);
    for (final (label, page) in <(String, Type)>[
      ('Skills', SkillsPage),
      ('Schedules', SchedulesPage),
      ('Access & devices', AccessDevicesPage),
      ('Diagnostics', DiagnosticsPage),
    ]) {
      await tester.enterText(find.byType(TextField), label);
      await tester.pumpAndSettle();
      await tester.tap(find.widgetWithText(SettingsRow, label));
      await tester.pumpAndSettle();
      expect(find.byType(page), findsOneWidget);
      if (page == SkillsPage) {
        await tester.tap(find.byTooltip('Back to settings'));
      } else if (page == SchedulesPage) {
        await tester.tap(find.byTooltip('Back'));
      } else {
        await tester.tap(find.byTooltip('Back to settings'));
      }
      await tester.pumpAndSettle();
    }
    expect(tester.takeException(), isNull);
  });

  testWidgets('index shows an empty search result and no workflow entries', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pumpPhone(tester, SettingsScreen(bridge: bridge), bridge);
    await tester.enterText(find.byType(TextField), 'workflow');
    await tester.pumpAndSettle();
    expect(find.text('No settings found'), findsOneWidget);
  });

  testWidgets(
    'model search opens a sheet and saves the model default revision',
    (tester) async {
      const values = api.ModelSettingsValues(
        maxOutputTokens: '',
        temperature: '1',
        topP: '',
        presencePenalty: '',
        frequencyPenalty: '',
        stops: '',
        format: 'default',
        schemaName: '',
        schema: '',
      );
      final bridge = FakeBridge()
        ..modelChoices = const [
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
                id: 'gpt-5',
                label: 'GPT-5',
                efforts: [],
                speedVariants: [],
              ),
            ],
          ),
        ]
        ..modelSettingsPage = const api.ModelSettingsPage(
          target: api.ModelSettingsTarget(
            providerId: 'openai',
            accountId: 'a1',
            modelId: 'gpt-5',
            catalogRevision: 9,
          ),
          revision: 7,
          hasChatOverride: false,
          modelDefault: values,
          effective: values,
          capabilities: api.ModelSettingsCapabilities(
            temperature: api.ModelSettingsLimit(
              min: 0,
              max: 2,
              defaultHint: '1',
            ),
            verbosity: [],
            text: false,
            json: false,
            jsonSchema: false,
          ),
        );
      await pumpPhone(
        tester,
        ModelOverridesPage(bridge: bridge, machineId: 'machine-a'),
        bridge,
      );
      await tester.enterText(find.byType(TextField), 'unavailable');
      await tester.pumpAndSettle();
      expect(find.text('No models found.'), findsOneWidget);
      await tester.enterText(find.byType(TextField), 'GPT');
      await tester.pumpAndSettle();
      await tester.tap(find.text('GPT-5'));
      await tester.pumpAndSettle();
      expect(find.byType(BottomSheet), findsOneWidget);
      await tester.enterText(
        find.byKey(const ValueKey('model-setting-1')),
        '0.5',
      );
      await tester.ensureVisible(find.text('Save'));
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      final save = bridge.modelSettingsSaves.single;
      expect(save.scopeModelDefault, isTrue);
      expect(save.target.chatId, isNull);
      expect(save.target.accountId, 'a1');
      expect(save.revision, 7);
      expect(save.values.temperature, '0.5');
      expect(find.byType(BottomSheet), findsNothing);
      expect(tester.takeException(), isNull);
    },
  );
}
