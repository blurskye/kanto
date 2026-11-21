import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/settings/settings_screen.dart';

import 'support/fake_bridge.dart';

/// Opens a Settings row, dragging the landing list down to it first.
Future<void> openRow(WidgetTester tester, String row) async {
  await tester.dragUntilVisible(
    find.text(row),
    find.byType(ListView),
    const Offset(0, -200),
  );
  await tester.ensureVisible(find.text(row));
  await tester.pumpAndSettle();
  await tester.tap(find.text(row));
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('network and import open real pages without a chosen machine', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(home: SettingsScreen(bridge: FakeBridge())),
    );
    await tester.pumpAndSettle();

    await openRow(tester, 'Network & proxies');
    expect(find.text('No machine is chosen.'), findsOneWidget);
    await tester.tap(find.byTooltip('Back to settings'));
    await tester.pumpAndSettle();

    await openRow(tester, 'Import & export');
    expect(find.text('Import & export'), findsOneWidget);
    expect(find.text('No machine is chosen.'), findsOneWidget);
  });
}
