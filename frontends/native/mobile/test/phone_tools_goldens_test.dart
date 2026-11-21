import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/theme.dart';
import 'package:kanto/src/workspace/workspace_panel.dart';

import 'phone_tools_test.dart' show ToolsBridge, seedBrowserRecent, terminalCells;
import 'support/golden_fonts.dart';

void main() {
  setUpAll(loadPhoneFonts);
  for (final screen in [
    'pane_keys_dark',
    'pane_keys_light',
    'list',
    'sheet',
    'system_browser_dark',
    'system_browser_light',
    'browser_toast',
    'browser',
    'terminal',
    'editor',
    'subagents',
    'subagent_detail',
  ]) {
    testWidgets('Phone tools $screen', (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final bridge = ToolsBridge()
        ..fileName = 'pipeline.py'
        ..source =
            'from dataclasses import dataclass\nfrom statistics import mean\n\n@dataclass\nclass ResearchConfig:\n    window: int = 30\n    min_samples: int = 12\n\ndef summarize(observations, config):\n    samples = observations[-config.window:]\n    if len(samples) < config.min_samples:\n        return None\n    return mean(samples)\n';
      bridge.terminal = api.PhoneTerminalView(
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
      final paneKeys = screen.startsWith('pane_keys');
      final systemBrowser = screen.startsWith('system_browser');
      final browserToast = screen == 'browser_toast';
      final subagentDetail = screen == 'subagent_detail';
      final theme = kantoTheme(
        screen.endsWith('_light') ? Brightness.light : Brightness.dark,
      );
      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: theme,
          home: WorkspacePanel(bridge: bridge, machineId: 'a', chatId: 1),
        ),
      );
      await tester.pumpAndSettle();
      if (screen == 'sheet') {
        // The sheet lists open tools: open a blank browser tab first.
        await tester.tap(find.text('Browser'));
        await tester.pumpAndSettle();
        bridge.browser.add(
          api.PhoneBrowserUpdate.view(view: bridge.browserView),
        );
        await tester.pumpAndSettle();
        await tester.tap(find.byTooltip('Tools, 1 open'));
      } else if (systemBrowser || browserToast) {
        await tester.tap(find.text('Browser'));
        await tester.pumpAndSettle();
        bridge.browser.add(
          api.PhoneBrowserUpdate.view(
            view: api.PhoneBrowserView(
              session: BigInt.from(41),
              url: 'https://en.wikipedia.org/wiki/Web_browser',
              title: 'Web browser',
              tabs: const [],
              agentGrant: 'none',
              lease: Uint8List(16),
            ),
          ),
        );
        await tester.pumpAndSettle();
        if (browserToast) {
          bridge.failBrowserInput = true;
          await tester.tap(find.byTooltip('Reload'));
        } else {
          await tester.tap(find.byTooltip('More'));
        }
      } else if (subagentDetail) {
        bridge.failStop = true;
        bridge.phoneWorkers = const [
          api.PhoneWorker(
            runId: 'child-run',
            chatId: 8,
            name: 'Sol',
            assignment: 'Verify the regression tests',
            status: 'Working',
            active: true,
            error: 'Private worker detail',
          ),
        ];
        await tester.tap(find.text('Subagents'));
        await tester.pump();
        await tester.pump();
        await tester.tap(find.text('Verify the regression tests'));
        await tester.pumpAndSettle();
        await tester.tap(find.widgetWithText(OutlinedButton, 'Stop'));
      } else if (screen != 'list') {
        final label = paneKeys
            ? 'Editor'
            : screen[0].toUpperCase() + screen.substring(1);
        await tester.tap(find.text(label));
        await tester.pumpAndSettle();
        if (screen == 'terminal') {
          await tester.tap(find.text('Open Terminal'));
          await tester.pumpAndSettle();
          FocusManager.instance.primaryFocus?.unfocus();
        } else if (screen == 'editor' || paneKeys) {
          await tester.tap(find.byTooltip('Open file'));
          await tester.pumpAndSettle();
          await tester.tap(find.text('pipeline.py'));
          await tester.pumpAndSettle();
          if (paneKeys) {
            await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
            await tester.sendKeyEvent(LogicalKeyboardKey.keyJ);
            await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
            await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
          }
        }
      }
      if (screen == 'browser') {
        await seedBrowserRecent(tester, bridge);
      }
      await tester.pumpAndSettle();
      if (browserToast || subagentDetail) {
        expect(
          find.text(
            browserToast
                ? "Couldn't open the page. Try again."
                : "Couldn't stop it. Try again.",
          ),
          findsOneWidget,
        );
      }
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile(
          paneKeys || systemBrowser
              ? 'goldens/phone_$screen.png'
              : 'goldens/phone_tools_$screen.png',
        ),
      );
      expect(tester.takeException(), isNull);
      await tester.pumpWidget(const SizedBox());
      await tester.pump();
      await bridge.browser.close();
    });
  }
}
