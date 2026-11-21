import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/schedule_create_page.dart';
import 'package:kanto/src/settings/schedules_page.dart';
import 'package:kanto/src/settings/skills_page.dart';
import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';
import 'support/golden_fonts.dart';

const _readError = 'Private machine detail';
const _pauseFailure = "Couldn't pause the schedule. Try again.";
const _removeFailure = "Couldn't remove the schedule. Try again.";
const _installFailure = "Couldn't install the skill. Try again.";
const _schedule = api.ScheduleRow(
  id: 'daily',
  revision: 2,
  name: 'Morning summary',
  paused: false,
  nextAt: null,
  supportReason: null,
);
const _skill = api.PhoneSkillCopy(
  target: api.PhoneSkillTarget(
    name: 'review',
    scope: api.PhoneSkillScope.personal,
  ),
  description: 'Reviews changes',
  enabled: true,
  path: '/skills/review',
  precedence: 1,
  updatable: false,
  scopeLabel: 'Global',
);

class _FailingBridge extends FakeBridge {
  int scheduleReadFailures = 1, choiceReadFailures = 1, skillReadFailures = 1;
  bool rejectChanges = true, rejectPreview = false;
  final scheduleAttempts = <String>[];
  int previewAttempts = 0, installAttempts = 0, toggleAttempts = 0;
  String? scheduleRequest;

  @override
  Future<List<api.ScheduleRow>> schedulesList(String machineId) async {
    if (scheduleReadFailures > 0) {
      scheduleReadFailures--;
      throw StateError(_readError);
    }
    return schedulesValue;
  }

  @override
  Future<String> poolForm(String machineId) async {
    if (choiceReadFailures-- > 0) throw StateError(_readError);
    return super.poolForm(machineId);
  }

  @override
  Future<void> setSchedulePaused({
    required String machineId,
    required String id,
    required int revision,
    required bool paused,
  }) async {
    scheduleAttempts.add(paused ? 'pause' : 'resume');
    if (rejectChanges) throw StateError(_readError);
    return super.setSchedulePaused(
      machineId: machineId,
      id: id,
      revision: revision,
      paused: paused,
    );
  }

  @override
  Future<void> removeSchedule({
    required String machineId,
    required String id,
    required int revision,
  }) async {
    scheduleAttempts.add('remove');
    throw StateError(_readError);
  }

  @override
  Future<void> saveSchedule(String machineId, String request) async {
    scheduleRequest = request;
    throw StateError(_readError);
  }

  @override
  Future<api.PhoneSkillPage> skillsList(
    String machineId, {
    api.PhoneSkillListingScope scope =
        const api.PhoneSkillListingScope.personal(),
    int limit = 100,
    String? cursor,
  }) async {
    if (skillReadFailures > 0) {
      skillReadFailures--;
      throw StateError(_readError);
    }
    return super.skillsList(
      machineId,
      scope: scope,
      limit: limit,
      cursor: cursor,
    );
  }

  @override
  Future<void> setSkillEnabled({
    required String machineId,
    required String name,
    required bool enabled,
  }) async {
    toggleAttempts++;
    if (rejectChanges) throw StateError(_readError);
    return super.setSkillEnabled(
      machineId: machineId,
      name: name,
      enabled: enabled,
    );
  }

  @override
  Future<String> previewSkills(String machineId, String source) async {
    previewAttempts++;
    if (rejectPreview) throw StateError(_readError);
    return super.previewSkills(machineId, source);
  }

  @override
  Future<void> installSkill(String machineId, String request) async {
    installAttempts++;
    if (rejectChanges) throw StateError(_readError);
    return super.installSkill(machineId, request);
  }
}

Future<void> pump(WidgetTester tester, Widget page) async {
  await tester.pumpWidget(MaterialApp(home: page));
  await tester.pumpAndSettle();
}

void main() {
  setUpAll(loadPhoneFonts);

  testWidgets(
    'schedule reads recover quietly and rejected changes use one toast',
    (tester) async {
      final bridge = _FailingBridge()
        ..schedulesValue = [
          _schedule,
          const api.ScheduleRow(
            id: 'paused',
            revision: 1,
            name: 'Evening summary',
            paused: true,
            nextAt: null,
            supportReason: _readError,
          ),
        ];
      await pump(tester, SchedulesPage(bridge: bridge, machineId: 'desk'));
      expect(find.textContaining(_readError), findsNothing);
      expect(find.text('Morning summary'), findsNothing);
      await tester.pump(const Duration(seconds: 1));
      await tester.pump();
      expect(find.text('Morning summary'), findsOneWidget);
      expect(find.textContaining(_readError), findsNothing);
      expect(find.text('Evening summary'), findsOneWidget);
      expect(find.text('Resume'), findsNothing);
      expect(find.byTooltip('Remove Evening summary'), findsOneWidget);

      await tester.tap(find.text('Pause'));
      await tester.pumpAndSettle();
      expect(find.text(_pauseFailure), findsOneWidget);
      await tester.tap(find.byTooltip('Remove Morning summary'));
      await tester.pumpAndSettle();
      await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
      await tester.pumpAndSettle();
      expect(find.text(_removeFailure), findsOneWidget);
      expect(find.text(_pauseFailure), findsNothing);
      expect(find.textContaining(_readError), findsNothing);

      bridge
        ..rejectChanges = false
        ..scheduleReadFailures = 1
        ..schedulesValue = [];
      await tester.tap(find.text('Pause'));
      await tester.pumpAndSettle();
      expect(find.text('Morning summary'), findsOneWidget);
      expect(find.text(_pauseFailure), findsNothing);
      expect(find.text(_removeFailure), findsNothing);
      await tester.pump(const Duration(seconds: 1));
      await tester.pump();
      expect(find.text('Morning summary'), findsNothing);
      expect(bridge.scheduleAttempts, ['pause', 'remove', 'pause']);
    },
  );

  testWidgets(
    'schedule choices recover quietly and a rejected save keeps the draft',
    (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final bridge = _FailingBridge()
        ..poolFormValue = jsonEncode({
          'accounts': [
            {
              'id': 'account',
              'label': 'Work',
              'provider_id': 'provider',
              'models': [
                {'id': 'model', 'label': 'Sonnet'},
              ],
            },
          ],
        });
      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: kantoTheme(Brightness.dark),
          home: ScheduleCreatePage(bridge: bridge, machineId: 'desk'),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.textContaining(_readError), findsNothing);
      expect(find.text('Name'), findsNothing);
      await tester.pump(const Duration(seconds: 1));
      await tester.pump();
      final name = find.widgetWithText(TextFormField, 'Name');
      await tester.enterText(name, 'Morning summary');
      await tester.enterText(
        find.widgetWithText(TextFormField, 'Prompt'),
        'Read the notes',
      );
      final model = find.text('Account and model');
      await tester.ensureVisible(model);
      await tester.tap(model);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Sonnet · Work').last);
      await tester.pumpAndSettle();
      final limits = [
        'Model attempts',
        'Tool operations',
        'Parallel workers',
        'Elapsed seconds',
      ];
      for (final label in limits) {
        final field = find.widgetWithText(TextFormField, label);
        await tester.ensureVisible(field);
        await tester.enterText(field, '3');
      }
      FocusManager.instance.primaryFocus?.unfocus();
      final save = find.text('Save schedule');
      await tester.ensureVisible(save);
      await tester.tap(save);
      await tester.pumpAndSettle();

      const line = "Couldn't save the schedule. Try again.";
      expect(find.text(line), findsOneWidget);
      expect(find.textContaining(_readError), findsNothing);
      expect(
        tester.widget<TextFormField>(name).controller!.text,
        'Morning summary',
      );
      final definition = jsonDecode(bridge.scheduleRequest!)['definition'];
      expect(definition['prompt'], 'Read the notes');
      expect(definition['selection']['account_id'], 'account');
      expect(definition['limits'].values, [3, 3, 3, 3]);
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_schedule_save_dark.png'),
      );
      final elapsed = find.widgetWithText(TextFormField, 'Elapsed seconds');
      await tester.ensureVisible(elapsed);
      await tester.enterText(elapsed, '4');
      await tester.pump();
      expect(find.text(line), findsNothing);
    },
  );

  testWidgets(
    'skill reads recover silently and a rejected toggle leaves the choice alone',
    (tester) async {
      final bridge = _FailingBridge()
        ..skillsValue = [
          _skill,
          const api.PhoneSkillCopy(
            target: api.PhoneSkillTarget(
              name: 'summarize',
              scope: api.PhoneSkillScope.personal,
            ),
            description: 'Summarizes notes',
            enabled: false,
            path: '/skills/summarize',
            precedence: 1,
            updatable: false,
            scopeLabel: 'Global',
          ),
        ];
      await pump(tester, SkillsPage(bridge: bridge, machineId: 'desk'));
      expect(find.text('Loading skills…'), findsNothing);
      expect(find.textContaining(_readError), findsNothing);
      await tester.pump(const Duration(seconds: 1));
      await tester.pump();
      final tile = find.widgetWithText(SwitchListTile, 'review');
      await tester.tap(tile);
      await tester.pumpAndSettle();
      expect(
        find.text("Couldn't turn the skill off. Try again."),
        findsOneWidget,
      );
      expect(find.textContaining(_readError), findsNothing);
      expect(tester.widget<SwitchListTile>(tile).value, isTrue);
      final offTile = find.widgetWithText(SwitchListTile, 'summarize');
      await tester.tap(offTile);
      await tester.pumpAndSettle();
      expect(
        find.text("Couldn't turn the skill on. Try again."),
        findsOneWidget,
      );
      expect(tester.widget<SwitchListTile>(offTile).value, isFalse);
      expect(bridge.toggleAttempts, 2);
    },
  );

  testWidgets('preview and install rejections keep the source and review', (
    tester,
  ) async {
    final bridge = _FailingBridge()
      ..rejectPreview = true
      ..skillReadFailures = 0
      ..skillsValue = [_skill]
      ..skillPreviews =
          '[{"name":"review","description":"Review changes","has_scripts":false,"files":[],"total_files":0,"instructions":"Review carefully"}]';
    await pump(tester, SkillsPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.text('Install'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('From folder…'));
    await tester.pumpAndSettle();
    const source = '/skills/review';
    await tester.enterText(find.byType(TextField), source);
    await tester.pump();
    final preview = find.text('Preview');
    await tester.tap(preview);
    await tester.pumpAndSettle();
    const previewFailure = "Couldn't preview the skill. Try again.";
    expect(find.text(previewFailure), findsOneWidget);
    expect(find.text(source), findsOneWidget);

    bridge.rejectPreview = false;
    await tester.tap(preview);
    await tester.pumpAndSettle();
    expect(find.text(previewFailure), findsNothing);
    bridge.rejectPreview = true;
    await tester.tap(preview);
    await tester.pumpAndSettle();
    expect(find.text(previewFailure), findsOneWidget);
    expect(find.text('Review carefully'), findsOneWidget);
    final install = find.text('Install globally');
    await tester.tap(install);
    await tester.pumpAndSettle();
    expect(find.text(previewFailure), findsNothing);
    expect(find.text(_installFailure), findsOneWidget);
    expect(find.textContaining(_readError), findsNothing);
    expect(find.text('Review carefully'), findsOneWidget);
    expect(find.text(source), findsOneWidget);

    bridge
      ..rejectChanges = false
      ..skillReadFailures = 1;
    await tester.tap(install);
    await tester.pumpAndSettle();
    expect(find.byType(TextField), findsNothing);
    expect(find.text(_installFailure), findsNothing);
    expect(find.text('review'), findsOneWidget);
    await tester.pump(const Duration(seconds: 1));
    expect(bridge.previewAttempts, 3);
    expect(bridge.installAttempts, 2);
    expect(bridge.installedSkills, hasLength(1));
    expect(jsonDecode(bridge.installedSkills.single)['scope'], 'personal');
    expect(find.text('Installed globally.'), findsOneWidget);
  });

  testWidgets(
    'a supported paused schedule offers Resume and shows its next run',
    (tester) async {
      final bridge = _FailingBridge()
        ..scheduleReadFailures = 0
        ..schedulesValue = [
          api.ScheduleRow(
            id: 'daily',
            revision: 2,
            name: 'Morning summary',
            paused: true,
            nextAt: 1700000000,
            supportReason: null,
          ),
        ];
      await pump(tester, SchedulesPage(bridge: bridge, machineId: 'desk'));

      expect(find.text('Morning summary'), findsOneWidget);
      expect(find.text('Paused'), findsOneWidget);
      expect(find.textContaining('Next: '), findsOneWidget);
      expect(find.text('Resume'), findsOneWidget);
      await tester.tap(find.text('Resume'));
      await tester.pumpAndSettle();
      expect(
        find.text("Couldn't resume the schedule. Try again."),
        findsOneWidget,
      );
      expect(bridge.scheduleAttempts, ['resume']);
    },
  );

  testWidgets(
    'pausing a schedule saves it against the revision the page read',
    (tester) async {
      final bridge = FakeBridge()
        ..schedulesValue = [
          api.ScheduleRow(
            id: 'daily',
            revision: 2,
            name: 'Morning summary',
            paused: false,
            nextAt: null,
            supportReason: null,
          ),
        ];
      await pump(tester, SchedulesPage(bridge: bridge, machineId: 'desk'));

      await tester.tap(find.text('Pause'));
      await tester.pumpAndSettle();

      final change = bridge.pauseChanges.single;
      expect(change.id, 'daily');
      expect(change.revision, 2);
      expect(change.paused, isTrue);
    },
  );

  testWidgets('removing a schedule asks first', (tester) async {
    final bridge = FakeBridge()
      ..schedulesValue = [
        api.ScheduleRow(
          id: 'daily',
          revision: 2,
          name: 'Morning summary',
          paused: false,
          nextAt: null,
          supportReason: null,
        ),
      ];
    await pump(tester, SchedulesPage(bridge: bridge, machineId: 'desk'));

    await tester.tap(find.byTooltip('Remove Morning summary'));
    await tester.pumpAndSettle();
    expect(find.text('Remove Morning summary?'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await tester.pumpAndSettle();

    expect(bridge.removedSchedules.single, 'daily');
  });

  testWidgets('skills show their scopes and turning one off saves it', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..skillsValue = [
        api.PhoneSkillCopy(
          target: api.PhoneSkillTarget(
            name: 'review',
            scope: api.PhoneSkillScope.personal,
          ),
          description: 'Reviews changes',
          enabled: true,
          path: '/skills/review',
          precedence: 1,
          updatable: false,
          scopeLabel: 'Global',
        ),
      ];
    await pump(tester, SkillsPage(bridge: bridge, machineId: 'desk'));

    expect(find.text('review'), findsOneWidget);
    expect(find.textContaining('Global'), findsOneWidget);

    await tester.tap(find.widgetWithText(SwitchListTile, 'review'));
    await tester.pumpAndSettle();

    expect(bridge.skillChanges.single.name, 'review');
    expect(bridge.skillChanges.single.enabled, isFalse);
  });
  testWidgets('skill install sends the chosen authorized project directory', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..botProjectsValue = [
        const api.ProjectChoice(value: 'directory-7', label: 'Garden'),
      ]
      ..skillPreviews =
          '[{"name":"review","description":"Review changes","has_scripts":false,"files":[],"total_files":0,"instructions":"Review carefully"}]';
    await pump(tester, SkillsPage(bridge: bridge, machineId: 'desk'));
    await tester.tap(find.text('Install'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('From folder…'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), '/skills/review');
    await tester.pump();
    await tester.tap(find.text('Preview'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Global'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Garden'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Install').last);
    await tester.pumpAndSettle();
    expect(jsonDecode(bridge.installedSkills.single), {
      'source': '/skills/review',
      'name': 'review',
      'scope': 'project',
      'project_directory_id': 'directory-7',
    });
  });

  testWidgets(
    'git modal requires a current preview and cancel leaves installation alone',
    (tester) async {
      final bridge = FakeBridge()
        ..skillPreviews =
            '[{"name":"review","description":"Review changes","has_scripts":false,"files":[{"path":"SKILL.md","bytes":20}],"total_files":1,"instructions":"Review carefully"}]';
      await pump(tester, SkillsPage(bridge: bridge, machineId: 'desk'));
      expect(find.byType(TextField), findsNothing);
      await tester.tap(find.text('Install'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('From git URL…'));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byType(TextField),
        'https://github.com/owner/skills.git',
      );
      await tester.pump();
      await tester.tap(find.text('Install globally'));
      expect(bridge.installedSkills, isEmpty);
      await tester.tap(find.text('Preview'));
      await tester.pumpAndSettle();
      expect(find.text('Files · 1'), findsOneWidget);
      expect(find.text('Review carefully'), findsOneWidget);
      await tester.enterText(
        find.byType(TextField),
        'https://github.com/other/skills.git',
      );
      await tester.pump();
      expect(find.text('Review carefully'), findsNothing);
      await tester.tap(find.text('Install globally'));
      expect(bridge.installedSkills, isEmpty);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(find.byType(TextField), findsNothing);
    },
  );
}
