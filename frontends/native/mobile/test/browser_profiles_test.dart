import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/settings/browser_profiles_page.dart';
import 'package:kanto/src/settings/phone_settings_dropdown.dart';
import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';

class BrowserProfilesFixture extends FakeBridge {
  int revision = 5;
  String defaultId = 'personal';
  String? agent;
  final profiles = {'personal': 'Personal', 'work': 'Work'};
  Completer<void> reply = Completer<void>();
  final writes = <Map<String, dynamic>>[];

  @override
  Future<String> phoneBrowserProfiles(String machineId) async => jsonEncode({
    'revision': revision,
    'default_profile': defaultId,
    'agent_profile': agent,
    'profiles': [
      for (final profile in profiles.entries) {'id': profile.key, 'name': profile.value},
    ],
  });

  @override
  Future<String> phoneChangeBrowserProfiles(String machineId, String requestJson) async {
    final request = jsonDecode(requestJson) as Map<String, dynamic>;
    writes.add(request);
    await reply.future;
    final change = request['change'] as Map<String, dynamic>;
    final id = change['id'] as String?;
    switch (change['action']) {
      case 'create': profiles['new'] = change['name'] as String;
      case 'rename': profiles[id!] = change['name'] as String;
      case 'set_default': defaultId = id!;
      case 'set_agent': agent = id;
      case 'delete': profiles.remove(id);
    }
    revision++;
    return phoneBrowserProfiles(machineId);
  }
}

void main() {
  testWidgets('a rejected agent profile stays selected and clears on edit', (
    tester,
  ) async {
    final bridge = BrowserProfilesFixture();
    await tester.pumpWidget(MaterialApp(
      theme: kantoTheme(Brightness.light),
      home: BrowserProfilesPage(bridge: bridge, machineId: 'a'),
    ));
    await tester.pumpAndSettle();
    final picker = find.byType(PhoneSettingsDropdown<String>);
    await tester.tap(picker);
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(ListTile, 'Work').last);
    await tester.pumpAndSettle();
    bridge.reply.completeError(StateError('private detail'));
    await tester.pumpAndSettle();
    expect(find.text('Separate session (signed out)'), findsOneWidget);
    final error = find.text("Couldn't change the agent profile. Try again.");
    expect(error, findsOneWidget);
    await tester.tap(find.text('Add profile'));
    await tester.pumpAndSettle();
    expect(find.text('New profile'), findsOneWidget);
    expect(error, findsNothing);
  });

  const cases = [
    ('create', 'Save', "Couldn't save the profile. Try again."),
    ('rename', 'Save', "Couldn't save the profile. Try again."),
    ('set_default', 'Make default', "Couldn't change the default profile. Try again."),
    ('delete', 'Delete', "Couldn't delete the profile. Try again."),
    ('set_agent', 'Agent profile', "Couldn't change the agent profile. Try again."),
  ];
  for (final (action, label, failure) in cases) {
    for (final succeeds in [false, true]) {
      testWidgets('$action profile: pending and completion ($succeeds)', (tester) async {
        final bridge = BrowserProfilesFixture();
        await tester.pumpWidget(MaterialApp(
          theme: kantoTheme(Brightness.light),
          home: BrowserProfilesPage(bridge: bridge, machineId: 'a'),
        ));
        await tester.pumpAndSettle();
        Finder control;
        if (action == 'set_agent') {
          control = find.byType(PhoneSettingsDropdown<String>);
          await tester.tap(control);
          await tester.pumpAndSettle();
          await tester.tap(find.text('Work').last);
        } else {
          await tester.tap(find.text(action == 'create' ? 'Add profile' : 'Work').first);
          await tester.pumpAndSettle();
          if (action == 'create' || action == 'rename') {
            await tester.enterText(find.byType(TextField), 'Research');
            await tester.pump();
          }
          control = switch (action) {
            'set_default' => find.widgetWithText(OutlinedButton, label),
            'delete' => find.widgetWithText(TextButton, label),
            _ => find.widgetWithText(FilledButton, label),
          };
          await tester.tap(control);
          if (action == 'delete') {
            await tester.pumpAndSettle();
            await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
          }
        }
        await tester.pumpAndSettle();
        expect(bridge.writes.single['expected_revision'], 5);
        final change = bridge.writes.single['change'] as Map<String, dynamic>;
        expect(change['action'], action);
        if (action == 'set_agent') expect(change, {'action': 'set_agent', 'id': 'work'});
        final widget = tester.widget(control);
        expect(switch (widget) {
          ButtonStyleButton(:final onPressed) => onPressed,
          PhoneSettingsDropdown<String>(:final onChanged) => onChanged,
          _ => throw StateError('Wrong control'),
        }, isNull);
        if (succeeds) {
          bridge.reply.complete();
        } else {
          bridge.reply.completeError(StateError('private detail'));
        }
        await tester.pumpAndSettle();
        expect(find.text(failure), succeeds ? findsNothing : findsOneWidget);
        expect(find.textContaining('private detail'), findsNothing);
        if (!succeeds) return;
        switch (action) {
          case 'create' || 'rename': expect(find.text('Research').hitTestable(), findsOneWidget);
          case 'set_default': expect(find.text('This is the default'), findsOneWidget);
          case 'delete': expect(find.text('Work'), findsNothing);
          case 'set_agent': expect(tester.widget<PhoneSettingsDropdown<String>>(control).initialValue, 'work');
        }
      });
    }
  }
}
