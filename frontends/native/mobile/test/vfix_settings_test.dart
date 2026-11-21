import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/settings/model_overrides_page.dart';
import 'package:kanto/src/settings/editor_terminal_page.dart';
import 'package:kanto/src/settings/context_memory_page.dart';
import 'package:kanto/src/settings/phone_settings_detail.dart';
import 'package:kanto/src/theme.dart';
import 'support/fake_bridge.dart';

void main() {
  testWidgets('all-model codemode saves the observed configuration revision', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.dark),
        home: ModelOverridesPage(bridge: bridge, machineId: 'a'),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('All models'));
    await tester.pumpAndSettle();
    await tester.tap(find.byType(DropdownButtonFormField<String>).last);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Off').last);
    await tester.pumpAndSettle();
    final saved = jsonDecode(bridge.editorSaves.single);
    expect(saved['revision'], 1);
    expect(saved['preferences']['codemode'], 'off');
    expect(saved['preferences']['editor']['vim_mode'], false);
    expect(find.text('Codemode off'), findsOneWidget);
  });

  testWidgets('editor disclosure saves code tools without replacing commands', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.dark),
        home: EditorTerminalPage(bridge: bridge, machineId: 'a'),
      ),
    );
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('More settings'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('More settings'));
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('Language server access'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Language server access'));
    await tester.pumpAndSettle();
    await tester.tap(find.byType(Switch).at(1));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    final saved = jsonDecode(
      bridge.editorSaves.single,
    )['preferences']['editor'];
    expect(saved['code_tools'], true);
    expect(saved['format_after_edits'], false);
    expect(saved['external_editor'], null);
  });

  testWidgets('memory-off keeps the saved-memory browser disabled', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.dark),
        home: ContextMemoryPage(bridge: FakeBridge(), machineId: 'a'),
      ),
    );
    await tester.pumpAndSettle();
    final saved = find.widgetWithText(PhoneSettingsTile, 'Saved memories');
    expect(tester.widget<PhoneSettingsTile>(saved).onTap, isNull);
    await tester.tap(find.text('Saved memories'));
    await tester.pumpAndSettle();
    expect(find.text('Context & memory'), findsOneWidget);
    expect(saved, findsOneWidget);
  });
}
