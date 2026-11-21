import 'dart:io';
import 'dart:ui' as ui;
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/settings_screen.dart';
import 'package:kanto/src/settings/quota_usage_page.dart';
import 'package:kanto/src/settings/provider_accounts_page.dart';
import 'package:kanto/src/settings/model_overrides_page.dart';
import 'package:kanto/src/settings/agents_page.dart';
import 'package:kanto/src/settings/context_memory_page.dart';
import 'package:kanto/src/settings/media_voice_page.dart';
import 'package:kanto/src/settings/editor_terminal_page.dart';
import 'package:kanto/src/theme.dart';
import '../support/fake_bridge.dart';

void main() {
  setUpAll(() async {
    for (final (family, path) in [
      ('Phone Sans', 'assets/fonts/Inter-Regular.ttf'),
      ('Phone Mono', 'assets/fonts/JetBrainsMono-Regular.ttf'),
      ('MaterialIcons', 'test/fonts/MaterialIcons-Regular.otf'),
    ]) {
      await (FontLoader(family)..addFont(
            Future.value(ByteData.sublistView(await File(path).readAsBytes())),
          ))
          .load();
    }
  });
  testWidgets('capture the eight focused settings screens', (tester) async {
    tester.view.physicalSize = const Size(780, 1688);
    tester.view.devicePixelRatio = 2;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    final bridge =
        FakeBridge(
            machines: const [
              api.MachineSummary(id: 'a', label: 'master64', isDefault: true),
            ],
          )
          ..agentsValue = const [
            api.AgentRow(
              modelReadiness: api.AgentModelReadiness.notSelected,
              id: 'sisyphus',
              name: 'Sisyphus',
              role: 'Chats · Subagent',
              description: '',
              modelLine: '',
              icon: '',
            ),
          ]
          ..memorySettingsValue = api.MemorySettingsView(
            revision: 1,
            mode: 'off',
            modeLabel: 'Off',
            modeHelp: '',
            budgetTokens: 2000,
          );
    for (final (name, page) in <(String, Widget)>[
      ('s00-settings-index', SettingsScreen(bridge: bridge, machineId: 'a')),
      ('s05-quota-usage', QuotaUsagePage(bridge: bridge, machineId: 'a')),
      ('s06-providers', ProviderAccountsPage(bridge: bridge, machineId: 'a')),
      (
        's08-model-overrides',
        ModelOverridesPage(bridge: bridge, machineId: 'a'),
      ),
      ('s09-agents', AgentsPage(bridge: bridge, machineId: 'a')),
      ('s10-memory', ContextMemoryPage(bridge: bridge, machineId: 'a')),
      ('s11-media-voice', MediaVoicePage(bridge: bridge, machineId: 'a')),
      (
        's13-editor-terminal',
        EditorTerminalPage(bridge: bridge, machineId: 'a'),
      ),
    ]) {
      await tester.pumpWidget(const SizedBox.shrink());
      final key = GlobalKey();
      await tester.pumpWidget(
        RepaintBoundary(
          key: key,
          child: MaterialApp(
            debugShowCheckedModeBanner: false,
            theme: kantoTheme(Brightness.dark),
            home: page,
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull, reason: name);
      final boundary =
          key.currentContext!.findRenderObject()! as RenderRepaintBoundary;
      await tester.runAsync(() async {
        final image = await boundary.toImage(pixelRatio: 2);
        try {
          final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
          final file = File('build/screenshots/vfix/$name.png');
          await file.parent.create(recursive: true);
          await file.writeAsBytes(bytes!.buffer.asUint8List());
        } finally {
          image.dispose();
        }
      });
    }
  });
}
