// The phone dashboard against the crisp mock's shots p12 to p14.
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/dashboard/dashboard_screen.dart';
import 'package:kanto/src/theme.dart';

import 'support/dashboard_fixture.dart';
import 'support/golden_fonts.dart';

Future<void> _surface(
  WidgetTester tester,
  Brightness brightness, {
  DashboardBridge? bridge,
}) async {
  tester.view.physicalSize = const Size(390, 844);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(
      debugShowCheckedModeBanner: false,
      theme: kantoTheme(brightness),
      home: DashboardScreen(
        bridge: bridge ?? DashboardBridge(),
        machines: dashboardMachines,
        clock: () => dashboardNow,
        offsetMinutes: 0,
      ),
    ),
  );
  await _settle(tester);
}

// Faces and the live bars keep the tree busy, so no pumpAndSettle.
Future<void> _settle(WidgetTester tester) async {
  await tester.pump();
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 600));
}

void main() {
  setUpAll(loadPhoneFonts);

  for (final (mode, brightness) in [
    ('dark', Brightness.dark),
    ('light', Brightness.light),
  ]) {
    testWidgets('dashboard ($mode)', (tester) async {
      await _surface(tester, brightness);
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/dashboard_$mode.png'),
      );
    });
  }

  for (final fail in [false, true]) {
    testWidgets(
      fail ? 'dashboard reconnect failure' : 'dashboard broken rows',
      (tester) async {
        await _surface(
          tester,
          Brightness.dark,
          bridge: DashboardBridge()..refuse = fail ? 'Private detail' : null,
        );
        await tester.tap(find.text('11 more'));
        await _settle(tester);
        await Scrollable.ensureVisible(
          tester.element(find.text('Broken')),
          alignment: 0.03,
        );
        await _settle(tester);
        if (fail) {
          await tester.tap(find.text('Reconnect'));
          await _settle(tester);
        }
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile(
            fail
                ? 'goldens/dashboard_reconnect_failure.png'
                : 'goldens/dashboard_need_rows.png',
          ),
        );
      },
    );
  }

  testWidgets('dashboard answer sheet (dark)', (tester) async {
    await _surface(tester, Brightness.dark);
    await tester.tap(find.text('Answer').at(1));
    await _settle(tester);
    await expectLater(
      find.byType(MaterialApp),
      matchesGoldenFile('goldens/dashboard_sheet_dark.png'),
    );
  });

  testWidgets('dashboard timeline pinched out (dark)', (tester) async {
    await _surface(tester, Brightness.dark);
    final track = tester.getRect(find.textContaining('desync'));
    final y = track.bottom + 30;
    final left = await tester.startGesture(Offset(110, y), pointer: 1);
    final right = await tester.startGesture(Offset(280, y), pointer: 2);
    for (var step = 1; step <= 5; step++) {
      await left.moveTo(Offset(110 + 12.0 * step, y));
      await right.moveTo(Offset(280 - 12.0 * step, y));
      await tester.pump(const Duration(milliseconds: 16));
    }
    await left.up();
    await right.up();
    await _settle(tester);
    await expectLater(
      find.byType(MaterialApp),
      matchesGoldenFile('goldens/dashboard_timeline_dark.png'),
    );
  });

  testWidgets('dashboard running and done (dark)', (tester) async {
    await _surface(tester, Brightness.dark);
    await tester.drag(find.byType(ListView), const Offset(0, -760));
    await _settle(tester);
    await expectLater(
      find.byType(MaterialApp),
      matchesGoldenFile('goldens/dashboard_today_dark.png'),
    );
  });
}
