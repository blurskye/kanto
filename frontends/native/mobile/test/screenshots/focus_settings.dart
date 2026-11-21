import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/connectors_page.dart';
import 'package:kanto/src/settings/extensions_mcp_page.dart';
import 'package:kanto/src/settings/pools_models_page.dart';
import 'package:kanto/src/settings/schedules_page.dart';
import 'package:kanto/src/settings/skills_page.dart';
import 'package:kanto/src/settings/tools_permissions_page.dart';
import 'package:kanto/src/theme.dart';

import '../support/fake_bridge.dart';

void main() {
  setUpAll(() async {
    for (final (family, path) in [
      ('Phone Sans', 'assets/fonts/Inter-Regular.ttf'),
      ('Phone Mono', 'assets/fonts/JetBrainsMono-Regular.ttf'),
      ('MaterialIcons', 'test/fonts/MaterialIcons-Regular.otf'),
    ]) {
      final loader = FontLoader(family)
        ..addFont(
          Future.value(ByteData.sublistView(await File(path).readAsBytes())),
        );
      await loader.load();
    }
  });
  testWidgets('capture the six focused settings pages', (tester) async {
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
          ..toolRulesValue = [
            for (final tool in [
              'exec_command',
              'apply_patch',
              'web_fetch',
              'browser',
              'subagent',
              'todo_write',
              'ask_memory',
              'ask_user',
              'create_project',
            ])
              api.ToolRuleRow(
                tool: tool,
                enabled: true,
                granted: true,
                rule: api.PhoneRule.allow,
              ),
          ];
    for (final (name, page) in <(String, Widget)>[
      ('s07-pools-models', PoolsModelsPage(bridge: bridge, machineId: 'a')),
      ('s14-extensions', ExtensionsMcpPage(bridge: bridge, machineId: 'a')),
      ('s15-skills', SkillsPage(bridge: bridge, machineId: 'a')),
      ('s16-connectors', ConnectorsPage(bridge: bridge, machineId: 'a')),
      ('s18-schedules', SchedulesPage(bridge: bridge, machineId: 'a')),
      ('s12-tools', ToolsPermissionsPage(bridge: bridge, machineId: 'a')),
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
          final file = File('build/screenshots/focus/$name.png');
          await file.parent.create(recursive: true);
          await file.writeAsBytes(bytes!.buffer.asUint8List());
        } finally {
          image.dispose();
        }
      });
    }
  });
}
