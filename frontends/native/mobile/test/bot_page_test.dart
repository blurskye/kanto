import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:image/image.dart' as image;
import 'package:kanto/src/bot_avatar.dart';
import 'package:kanto/src/chat/pending_sends.dart';
import 'package:kanto/src/chats/chats_screen.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/sidebar/bot_page.dart';
import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';
import 'support/golden_fonts.dart';

void main() {
  setUpAll(loadPhoneFonts);

  for (final brightness in Brightness.values) {
    testWidgets('new bot sheet (${brightness.name})', (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: kantoTheme(brightness),
          home: ChatsScreen(
            bridge: FakeBridge(
              machines: const [
                api.MachineSummary(id: 'm', label: 'desync', isDefault: true),
              ],
            ),
            pendingSends: PendingSends(),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.bySemanticsLabel('Open navigation'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Bots'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('New bot'));
      await tester.pumpAndSettle();
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/bot_new_${brightness.name}.png'),
      );
      await tester.tap(find.byTooltip('Close'));
      await tester.pumpAndSettle();
      expect(find.byType(BotPage), findsNothing);
      expect(find.text('New bot'), findsOneWidget);
      await tester.pumpWidget(const SizedBox.shrink());
    });
  }

  testWidgets('camera previews the picture and Create sends it', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..agentChoices = const [
        api.AgentChoice(
          id: 'default',
          name: 'Default',
          isMainAgent: true,
          isSubagent: false,
          defaultEffort: '',
          defaultEffortLabel: '',
        ),
      ];
    await tester.pumpWidget(
      MaterialApp(
        home: BotPage(
          bridge: bridge,
          machineId: 'm',
          pickImage: () async =>
              image.encodePng(image.Image(width: 8, height: 8)),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Change avatar'));
    await tester.pump();
    await tester.runAsync(() async {
      for (
        var attempt = 0;
        attempt < 100 &&
            tester.widget<BotAvatar>(find.byType(BotAvatar)).picture.isEmpty;
        attempt++
      ) {
        await Future<void>.delayed(const Duration(milliseconds: 20));
        await tester.pump();
      }
    });
    await tester.pumpAndSettle();
    final picture = tester.widget<BotAvatar>(find.byType(BotAvatar)).picture;
    expect(picture, startsWith('data:image/jpeg;base64,'));
    expect(find.byTooltip('New look'), findsNothing);
    await tester.enterText(find.byType(TextField).first, 'Researcher');
    await tester.tap(find.widgetWithText(OutlinedButton, 'Choose an agent'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Default').last);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Create bot'));
    await tester.pumpAndSettle();
    expect(bridge.savedBots.single.icon, picture);
    await tester.pumpWidget(const SizedBox.shrink());
  });

  testWidgets('Remove picture restores the face and Save clears icon', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await tester.pumpWidget(
      MaterialApp(
        home: BotPage(bridge: bridge, machineId: 'm', bot: _picturedBot),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Remove picture'));
    await tester.pumpAndSettle();
    expect(tester.widget<BotAvatar>(find.byType(BotAvatar)).picture, isEmpty);
    expect(tester.widget<BotAvatar>(find.byType(BotAvatar)).seed, 'original');
    expect(find.byTooltip('New look'), findsOneWidget);
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.savedBots.single.icon, isEmpty);
    await tester.pumpWidget(const SizedBox.shrink());
  });

  testWidgets('choosing Ask first saves only the chosen key', (tester) async {
    final bridge = FakeBridge();
    await tester.pumpWidget(
      MaterialApp(
        home: BotPage(bridge: bridge, machineId: 'm', bot: _defaultBot),
      ),
    );
    await tester.pumpAndSettle();
    final choice = find.descendant(
      of: find.byKey(const ValueKey('messages')),
      matching: find.widgetWithText(TextButton, 'Ask first'),
    );
    await tester.scrollUntilVisible(
      choice,
      150,
      scrollable: find.byType(Scrollable).first,
    );
    await tester.pumpAndSettle();
    await tester.tap(choice);
    await tester.pump();
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.savedBots.single.askFirst, ['commands', 'messages']);
  });

  testWidgets('New look changes and saves the generated face seed', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await tester.pumpWidget(
      MaterialApp(
        home: BotPage(bridge: bridge, machineId: 'm', bot: _defaultBot),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Remove picture'), findsNothing);
    await tester.tap(find.byTooltip('New look'));
    await tester.pumpAndSettle();
    final seed = tester.widget<BotAvatar>(find.byType(BotAvatar)).seed;
    expect(seed, isNot('original'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.savedBots.single.avatarSeed, seed);
    await tester.pumpWidget(const SizedBox.shrink());
  });

  testWidgets('camera is busy then shows only the image error under the face', (
    tester,
  ) async {
    final picked = Completer<Uint8List?>();
    await tester.pumpWidget(
      MaterialApp(
        home: BotPage(
          bridge: FakeBridge(),
          machineId: 'm',
          pickImage: () => picked.future,
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Change avatar'));
    await tester.pump();
    expect(
      find.descendant(
        of: find.byTooltip('Change avatar'),
        matching: find.byType(CircularProgressIndicator),
      ),
      findsOneWidget,
    );
    await tester.runAsync(() async {
      picked.complete(Uint8List.fromList([1, 2, 3]));
      await Future<void>.delayed(const Duration(milliseconds: 400));
    });
    await tester.pumpAndSettle();
    expect(find.text('Choose an image file.'), findsOneWidget);
    expect(find.byType(CircularProgressIndicator), findsNothing);
    await tester.pumpWidget(const SizedBox.shrink());
  });

  testWidgets('tapping the face picks and cancelling keeps the picture', (
    tester,
  ) async {
    var picks = 0;
    await tester.pumpWidget(
      MaterialApp(
        home: BotPage(
          bridge: FakeBridge(),
          machineId: 'm',
          bot: _picturedBot,
          pickImage: () async {
            picks++;
            return null;
          },
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byType(BotAvatar));
    await tester.pumpAndSettle();
    expect(picks, 1);
    expect(
      tester.widget<BotAvatar>(find.byType(BotAvatar)).picture,
      _picturedBot.icon,
    );
    expect(find.text('Choose an image file.'), findsNothing);
    await tester.pumpWidget(const SizedBox.shrink());
  });

  testWidgets('loaded names block duplicates but not the bot being edited', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(390, 1100);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    final bridge = FakeBridge()
      ..bots = [_defaultBot, _offBot]
      ..agentChoices = const [
        api.AgentChoice(
          id: 'default',
          name: 'Default',
          isMainAgent: true,
          isSubagent: false,
          defaultEffort: '',
          defaultEffortLabel: '',
        ),
      ];
    for (final editing in [false, true]) {
      await tester.pumpWidget(
        MaterialApp(
          key: ValueKey(editing),
          home: BotPage(
            bridge: bridge,
            machineId: 'm',
            bot: editing ? _defaultBot : null,
          ),
        ),
      );
      await tester.pumpAndSettle();
      if (!editing) {
        await tester.tap(
          find.widgetWithText(OutlinedButton, 'Choose an agent'),
        );
        await tester.pumpAndSettle();
        await tester.tap(find.text('Default').last);
        await tester.pumpAndSettle();
      } else {
        expect(find.text('That name is taken.'), findsNothing);
        expect(
          tester.widget<FilledButton>(find.byType(FilledButton)).onPressed,
          isNotNull,
        );
      }
      await tester.enterText(
        find.byType(TextField).first,
        editing ? '  HELPER  ' : '  RESEARCHER  ',
      );
      await tester.pumpAndSettle();
      expect(find.text('That name is taken.'), findsOneWidget);
      expect(
        tester.widget<FilledButton>(find.byType(FilledButton)).onPressed,
        isNull,
      );
      await tester.tap(find.text(editing ? 'Save' : 'Create bot'));
      expect(bridge.savedBots, isEmpty);
      await tester.enterText(find.byType(TextField).first, 'Unique name');
      await tester.pumpAndSettle();
      expect(find.text('That name is taken.'), findsNothing);
      expect(
        tester.widget<FilledButton>(find.byType(FilledButton)).onPressed,
        isNotNull,
      );
      await tester.pumpWidget(const SizedBox.shrink());
    }
  });

  testWidgets(
    'saved off or missing agent stays disabled without replacing choices',
    (tester) async {
      tester.view.physicalSize = const Size(390, 1100);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final bridge = FakeBridge();
      for (final present in [true, false]) {
        bridge.agentChoices = present
            ? const [
                api.AgentChoice(
                  id: 'default',
                  name: 'Default',
                  isMainAgent: false,
                  isSubagent: false,
                  defaultEffort: '',
                  defaultEffortLabel: '',
                ),
              ]
            : [];
        await tester.pumpWidget(
          MaterialApp(
            home: BotPage(bridge: bridge, machineId: 'm', bot: _offBot),
          ),
        );
        await tester.pumpAndSettle();
        expect(find.text('This agent is off. Choose another.'), findsOneWidget);
        expect(
          find.widgetWithText(OutlinedButton, 'saved-model'),
          findsOneWidget,
        );
        final trigger = find.widgetWithText(
          OutlinedButton,
          present ? 'Default' : 'default',
        );
        await tester.tap(trigger);
        await tester.pumpAndSettle();
        expect(find.text('Off'), findsOneWidget);
        expect(
          tester.widget<MenuItemButton>(find.byType(MenuItemButton)).onPressed,
          isNull,
        );
        await tester.tap(trigger);
        await tester.pumpAndSettle();
        await tester.tap(find.text('Save'));
        await tester.pumpAndSettle();
        expect(bridge.savedBots.last, _offBot);
        await tester.pumpWidget(const SizedBox.shrink());
      }
    },
  );

  testWidgets('missing bot options retry quietly without losing the draft', (
    tester,
  ) async {
    final bridge = _BotBridge();
    await tester.pumpWidget(
      MaterialApp(
        home: BotPage(bridge: bridge, machineId: 'm', bot: _offBot),
      ),
    );
    await tester.pump();
    await tester.enterText(find.byType(TextField).first, 'My draft');
    expect(find.textContaining('private read marker'), findsNothing);
    expect(find.widgetWithText(OutlinedButton, 'saved-model'), findsOneWidget);
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(bridge.agentReads, ['m', 'm']);
    expect(find.widgetWithText(OutlinedButton, 'Main'), findsOneWidget);
    expect(find.text('My draft'), findsOneWidget);
    await tester.pumpWidget(const SizedBox.shrink());
  });

  testWidgets('rejected Save shows one plain toast and keeps the draft', (
    tester,
  ) async {
    final bridge = _BotBridge()..rejectFirstRead = false;
    if (autoUpdateGoldenFiles) {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
    }
    await tester.pumpWidget(
      MaterialApp(
        debugShowCheckedModeBanner: !autoUpdateGoldenFiles,
        theme: autoUpdateGoldenFiles ? kantoTheme(Brightness.dark) : null,
        home: BotPage(bridge: bridge, machineId: 'm', bot: _offBot),
      ),
    );
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).first, 'My draft');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    const message = "Couldn't save the bot. Try again.";
    expect(find.text(message), findsOneWidget);
    expect(find.textContaining('private save marker'), findsNothing);
    expect(find.text('My draft'), findsOneWidget);
    expect(bridge.savedBots.single.name, 'My draft');
    if (autoUpdateGoldenFiles) {
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/capture_bot_save.png'),
      );
    }
    await tester.enterText(find.byType(TextField).first, 'Changed draft');
    await tester.pump();
    expect(find.text(message), findsNothing);
    await tester.pumpWidget(const SizedBox.shrink());
  });

  testWidgets('only the picker box opens agent choices', (tester) async {
    final bridge = FakeBridge()
      ..agentChoices = const [
        api.AgentChoice(
          id: 'main',
          name: 'Main',
          isMainAgent: true,
          isSubagent: false,
          defaultEffort: '',
          defaultEffortLabel: '',
        ),
      ];
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.dark),
        home: BotPage(bridge: bridge, machineId: 'm'),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Agent'));
    await tester.pumpAndSettle();
    expect(find.text('Main'), findsNothing);
    await tester.tap(find.widgetWithText(OutlinedButton, 'Choose an agent'));
    await tester.pumpAndSettle();
    expect(find.text('Main'), findsOneWidget);
    await tester.pumpWidget(const SizedBox.shrink());
  });
}

class _BotBridge extends FakeBridge {
  final agentReads = <String>[];
  bool rejectFirstRead = true;

  @override
  Future<List<api.AgentChoice>> agents(String machineId) async {
    agentReads.add(machineId);
    if (rejectFirstRead && agentReads.length == 1) {
      throw StateError('private read marker');
    }
    return const [
      api.AgentChoice(
        id: 'default',
        name: 'Main',
        isMainAgent: true,
        isSubagent: false,
        defaultEffort: '',
        defaultEffortLabel: '',
      ),
    ];
  }

  @override
  Future<api.BotInfo> saveBot(String machineId, api.BotInfo bot) async {
    savedBots.add(bot);
    throw StateError('private save marker');
  }
}

const _offBot = api.BotInfo(
  id: 'off',
  name: 'Helper',
  icon: '',
  avatarSeed: 'helper',
  instructions: '',
  agentId: 'default',
  provider: 'saved-provider',
  model: 'saved-model',
  effort: 'high',
  engine: api.BotEngine.sandbox(network: false),
  askFirst: ['commands'],
  secrets: [],
  projects: api.BotProjects.chosen(grants: []),
  revision: 1,
);

final _picturedBot = api.BotInfo(
  id: 'bot',
  name: 'Researcher',
  icon:
      'data:image/png;base64,${base64Encode(image.encodePng(image.Image(width: 8, height: 8)))}',
  avatarSeed: 'original',
  instructions: '',
  agentId: 'default',
  provider: '',
  model: '',
  effort: '',
  engine: const api.BotEngine.host(),
  askFirst: ['commands'],
  secrets: [],
  projects: const api.BotProjects.chosen(grants: []),
  revision: 1,
);

const _defaultBot = api.BotInfo(
  id: 'bot',
  name: 'Researcher',
  icon: 'agent',
  avatarSeed: 'original',
  instructions: '',
  agentId: 'default',
  provider: '',
  model: '',
  effort: '',
  engine: api.BotEngine.host(),
  askFirst: ['commands'],
  secrets: [],
  projects: api.BotProjects.chosen(grants: []),
  revision: 1,
);
