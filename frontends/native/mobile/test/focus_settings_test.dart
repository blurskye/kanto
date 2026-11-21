import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/hooks_page.dart';
import 'package:kanto/src/settings/appearance_page.dart';
import 'package:kanto/src/settings/general_profile_page.dart';
import 'package:kanto/src/settings/phone_preferences.dart';
import 'package:kanto/src/settings/hook_editor_page.dart';
import 'package:kanto/src/settings/notification_delivery.dart';
import 'package:kanto/src/settings/notifications_page.dart';
import 'package:kanto/src/settings/shortcuts_page.dart';
import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';

Future<void> _fonts() async {
  for (final (family, path) in [
    ('Phone Sans', 'assets/fonts/Inter-Regular.ttf'),
    ('Phone Mono', 'assets/fonts/JetBrainsMono-Regular.ttf'),
    ('MaterialIcons', 'test/fonts/MaterialIcons-Regular.otf'),
  ]) {
    final loader = FontLoader(family)
      ..addFont(
        Future.value(ByteData.sublistView(File(path).readAsBytesSync())),
      );
    await loader.load();
  }
}

Future<GlobalKey> _page(WidgetTester tester, Widget page) async {
  tester.view.physicalSize = const Size(780, 1688);
  tester.view.devicePixelRatio = 2;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  final boundary = GlobalKey();
  await tester.pumpWidget(
    RepaintBoundary(
      key: boundary,
      child: MaterialApp(
        debugShowCheckedModeBanner: false,
        theme: kantoTheme(Brightness.dark),
        home: page,
      ),
    ),
  );
  await tester.pumpAndSettle();
  return boundary;
}

Future<void> _capture(
  WidgetTester tester,
  GlobalKey boundary,
  String name,
) async {
  expect(tester.takeException(), isNull);
  await tester.runAsync(() async {
    final image =
        await (boundary.currentContext!.findRenderObject()!
                as RenderRepaintBoundary)
            .toImage(pixelRatio: 2);
    final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
    final file = File('build/screenshots/focus/$name.png');
    await file.parent.create(recursive: true);
    await file.writeAsBytes(bytes!.buffer.asUint8List());
    image.dispose();
  });
}

void main() {
  setUpAll(_fonts);

  testWidgets('unsupported notifications stay quiet and expose more choices', (
    tester,
  ) async {
    final boundary = await _page(tester, const NotificationsPage());
    for (final label in [
      'Run finished',
      'A bot needs your OK',
      'Agent has a question',
      'Run failed',
      'Quota low',
      'Mute notifications at set times',
    ]) {
      expect(find.text(label), findsOneWidget);
    }
    expect(
      find.text("Notifications aren't available on this device."),
      findsNothing,
    );
    await _capture(tester, boundary, 's03-notifications');
    await tester.tap(find.text('More notifications'));
    await tester.pumpAndSettle();
    await tester.scrollUntilVisible(find.text('Sound'), 100);
    expect(find.text('Scheduled prompt results'), findsOneWidget);
    expect(find.text('Expiring reset benefits'), findsOneWidget);
    expect(find.text('Sound'), findsOneWidget);
    expect(find.textContaining('has not reported sound support'), findsNothing);
  });

  testWidgets('a rejected Allow action shows one toast', (tester) async {
    final preferences = PhonePreferences(FakeBridge());
    final delivery = NotificationDelivery(FakeBridge(), preferences)
      ..permission = 'denied';
    addTearDown(delivery.dispose);
    addTearDown(preferences.dispose);
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    var requests = 0;
    messenger.setMockMethodCallHandler(NotificationDelivery.channel, (
      call,
    ) async {
      if (call.method == 'permission') return 'denied';
      requests++;
      throw PlatformException(code: 'raw-permission-marker');
    });
    addTearDown(
      () => messenger.setMockMethodCallHandler(
        NotificationDelivery.channel,
        null,
      ),
    );
    final boundary = await _page(
      tester,
      NotificationDeliveryScope(
        delivery: delivery,
        child: const NotificationsPage(),
      ),
    );
    await tester.tap(find.text('Allow'));
    await tester.pumpAndSettle();
    expect(requests, 1);
    expect(find.text('Allow'), findsOneWidget);
    expect(find.byType(PhoneSettingsToast), findsOneWidget);
    expect(
      find.text("Couldn't open notification settings. Try again."),
      findsOneWidget,
    );
    expect(find.textContaining('raw-permission-marker'), findsNothing);
    await _capture(tester, boundary, 's03-notifications-action');
    await tester.pump(const Duration(seconds: 5));
    await tester.pumpAndSettle();
    expect(find.byType(PhoneSettingsToast), findsNothing);
  });

  testWidgets(
    'appearance captures themes colors and general machine disclosures',
    (tester) async {
      final bridge = FakeBridge(
        machines: const [
          api.MachineSummary(id: 'a', label: 'master64', isDefault: true),
        ],
      )..devicePreferencesValue = phonePreferences();
      final preferences = PhonePreferences(bridge);
      await preferences.load();
      var boundary = await _page(
        tester,
        PhonePreferencesScope(
          preferences: preferences,
          child: AppearancePage(bridge: bridge),
        ),
      );
      await _capture(tester, boundary, 's02-appearance');
      await tester.tap(find.text('Ocean'));
      await tester.pumpAndSettle();
      expect(bridge.devicePreferencesSaves.last.themeLight, 1);
      expect(bridge.devicePreferencesSaves.last.themeDark, 1);
      await tester.tap(find.byTooltip('Use Rose in dark mode'));
      await tester.pumpAndSettle();
      expect(bridge.devicePreferencesSaves.last.themeLight, 1);
      expect(bridge.devicePreferencesSaves.last.themeDark, 5);
      await tester.tap(find.byTooltip('Accent #8b5cf6'));
      await tester.pumpAndSettle();
      expect(bridge.devicePreferencesSaves.last.accent, 0x8b5cf6);
      await preferences.update(
        phonePreferences(sendShortcut: api.PhoneSendShortcut.enter),
      );
      boundary = await _page(
        tester,
        PhonePreferencesScope(
          preferences: preferences,
          child: GeneralProfilePage(
            bridge: bridge,
            machineId: 'a',
            onOpenConnectedMachines: () {},
          ),
        ),
      );
      await _capture(tester, boundary, 's01-app');
      expect(find.text('Address'), findsOneWidget);
      expect(find.text('More settings'), findsOneWidget);
      expect(find.text('Developer mode'), findsNothing);
      await tester.tap(find.text('More settings'));
      await tester.pumpAndSettle();
      await tester.scrollUntilVisible(
        find.text('Developer mode'),
        200,
        scrollable: find.byType(Scrollable).first,
      );
      expect(find.text('Developer mode'), findsOneWidget);
    },
  );

  testWidgets('shortcuts phone groups search and hide desktop inline actions', (
    tester,
  ) async {
    final bridge = FakeBridge();
    final boundary = await _page(tester, ShortcutsPage(bridge: bridge));
    expect(find.text('All commands'), findsOneWidget);
    expect(find.text('General'), findsOneWidget);
    expect(find.text('Navigation'), findsOneWidget);
    expect(find.text('Remove'), findsNothing);
    expect(find.text('Built-in'), findsOneWidget);
    await _capture(tester, boundary, 's04-shortcuts');
    final list = find.byType(Scrollable).first;
    await tester.scrollUntilVisible(
      find.text('Select thinking'),
      250,
      scrollable: list,
    );
    await _capture(tester, boundary, 's04-shortcuts-chat');
    tester.state<ScrollableState>(list).position.jumpTo(0);
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'new chat');
    await tester.pumpAndSettle();
    expect(find.text('New chat'), findsOneWidget);
    expect(find.text('All commands'), findsNothing);
    await tester.enterText(find.byType(TextField), 'not a shortcut');
    await tester.pumpAndSettle();
    expect(find.text('No matching shortcuts.'), findsOneWidget);
  });

  testWidgets('shortcut recorder saves actual key chord and removes binding', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await _page(tester, ShortcutsPage(bridge: bridge));
    await tester.tap(find.text('New chat'));
    await tester.pumpAndSettle();
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyJ);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.pump();
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.shortcutOverrides['app.chat.new'][0]['key'], 'j');
    expect(bridge.shortcutOverrides['app.chat.new'][0]['control'], true);
    expect(bridge.shortcutOverrides['app.chat.new'][0]['alt'], true);
    await tester.tap(find.text('New chat'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Remove'));
    await tester.pumpAndSettle();
    expect(bridge.shortcutOverrides['app.chat.new'], isEmpty);
    expect(find.text('Unassigned'), findsOneWidget);
  });

  testWidgets(
    'hooks capture matches empty machine page and template saves disabled hook',
    (tester) async {
      final bridge =
          FakeBridge(
              machines: const [
                api.MachineSummary(id: 'a', label: 'master64', isDefault: true),
              ],
            )
            ..botProjectsValue = const [
              api.ProjectChoice(value: 'project-1', label: 'My project'),
            ];
      final boundary = await _page(
        tester,
        HooksPage(bridge: bridge, machineId: 'a'),
      );
      expect(find.text('No hooks yet'), findsOneWidget);
      expect(find.text('Hook permissions'), findsNothing);
      for (final label in [
        'Lint after edits',
        'Run tests before finishing',
        'Message me when a run ends',
      ]) {
        expect(find.text(label), findsOneWidget);
      }
      await _capture(tester, boundary, 's17-hooks');
      await tester.tap(find.text('Lint after edits'));
      await tester.pumpAndSettle();
      expect(find.text('Edit hook'), findsOneWidget);
      await tester.scrollUntilVisible(
        find.text('Project'),
        200,
        scrollable: find
            .descendant(
              of: find.byType(HookEditorPage),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      await _capture(tester, boundary, 'hooks-editor-empty');
      await tester.tap(
        find.widgetWithText(DropdownButtonFormField<String>, 'Project'),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('My project'));
      await tester.pumpAndSettle();
      await tester.drag(
        find.descendant(
          of: find.byType(HookEditorPage),
          matching: find.byType(ListView),
        ),
        const Offset(0, 500),
      );
      await tester.pumpAndSettle();
      await _capture(tester, boundary, 'hooks-editor-filled');
      await tester.scrollUntilVisible(
        find.text('Save hook'),
        200,
        scrollable: find
            .descendant(
              of: find.byType(HookEditorPage),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      await tester.tap(find.text('Save hook'));
      await tester.pumpAndSettle();
      expect(bridge.hookSaves, hasLength(1));
      expect(bridge.hookSaves.single['draft']['event'], 'after_file_edit');
      expect(bridge.hookSaves.single['draft']['failure_policy'], 'warn');
      expect(
        bridge.hookSaves.single['draft']['action']['command']['directory_id'],
        'project-1',
      );
      expect(
        bridge.hookSaves.single['draft']['action']['command']['arguments'],
        ['run', 'lint'],
      );
      expect(bridge.hooks.single['enabled'], false);
      await tester.tap(find.byTooltip('Back to settings'));
      await tester.pumpAndSettle();
      expect(find.text('Lint after edits'), findsNWidgets(2));
      await _capture(tester, boundary, 'hooks-list');
      await tester.tap(find.text('More actions'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Activity & test'));
      await tester.pumpAndSettle();
      expect(find.text('No activity yet'), findsOneWidget);
      await _capture(tester, boundary, 'hooks-activity');
    },
  );

  testWidgets('hook editor keeps draft on back until discard confirmed', (
    tester,
  ) async {
    final bridge = FakeBridge(
      machines: const [
        api.MachineSummary(id: 'a', label: 'master64', isDefault: true),
      ],
    );
    await _page(tester, HooksPage(bridge: bridge, machineId: 'a'));
    await tester.tap(find.text('+ New hook'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).first, 'My hook');
    await tester.tap(find.text('Back'));
    await tester.pumpAndSettle();
    expect(find.text('Discard hook edits?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(find.text('My hook'), findsOneWidget);
    expect(bridge.hookSaves, isEmpty);
  });
}
