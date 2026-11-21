import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/chat/chat_screen.dart';
import 'package:kanto/src/chat/pending_sends.dart';
import 'package:kanto/src/chats/chats_screen.dart';
import 'package:kanto/src/color_tokens.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/phone_preferences.dart';
import 'package:kanto/src/sidebar/chat_options.dart';
import 'package:kanto/src/sidebar/drawer_shell.dart';
import 'package:kanto/src/sidebar/relative_time.dart';
import 'package:kanto/src/sidebar/sidebar.dart';
import 'package:kanto/src/sidebar/sidebar_icons.dart';
import 'package:kanto/src/sidebar/sidebar_parts.dart';
import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';

final _now = nowSeconds();

final _groups = [
  api.ProjectGroup(
    projectId: 1,
    title: 'Research lab',
    chats: [
      api.ChatSummary(
        id: 7,
        title: 'Review the research pipeline',
        botIds: const ['kanto'],
        updatedAt: _now - 60,
      ),
      api.ChatSummary(
        id: 6,
        title: 'Sample-size guard review',
        botIds: const [],
        updatedAt: _now - 120,
      ),
      api.ChatSummary(
        id: 5,
        title: 'Oldest lab chat',
        botIds: const [],
        updatedAt: _now - 600,
      ),
    ],
  ),
  const api.ProjectGroup(projectId: 2, title: 'Empty project', chats: []),
  api.ProjectGroup(
    projectId: null,
    title: 'Chats',
    chats: [
      api.ChatSummary(
        id: 8,
        title: 'Unfiled chat',
        botIds: const [],
        updatedAt: _now - 30,
      ),
      api.ChatSummary(
        id: 9,
        title: 'Compare the source material',
        botIds: const ['kanto', 'research'],
        updatedAt: _now - 3 * 3600,
      ),
      api.ChatSummary(
        id: 10,
        title: 'Kanto thread',
        botIds: const ['kanto'],
        updatedAt: _now - 12 * 60,
      ),
    ],
  ),
];

api.BotInfo _bot(String id, String name) => api.BotInfo(
  id: id,
  name: name,
  icon: '',
  avatarSeed: id,
  instructions: '',
  agentId: '',
  provider: '',
  model: '',
  effort: '',
  engine: const api.BotEngine.host(),
  secrets: const [],
  projects: const api.BotProjects.chosen(grants: []),
  askFirst: ['commands'],
  revision: 1,
);

Finder _tap(String label) => find.byWidgetPredicate(
  (widget) => widget is DrawerTap && widget.label == label,
);

class _Calls {
  api.ChatSummary? opened;
  int? newProject;
  bool scheduled = false;
  api.BotInfo? openedBot;
  (api.ChatSummary, ChatChoice)? chatChoice;
}

Future<_Calls> _pump(
  WidgetTester tester, {
  Set<int> running = const {},
  api.AttentionFeed? attention,
  List<api.ProjectGroup>? groups,
  String? currentBotId,
  String machine = 'desync',
}) async {
  final calls = _Calls();
  tester.view.physicalSize = const Size(390, 844);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(
      theme: kantoTheme(Brightness.dark),
      home: Scaffold(
        body: SizedBox(
          width: 366,
          child: Sidebar(
            groups: groups ?? _groups,
            bots: [_bot('kanto', 'Kanto'), _bot('research', 'Research')],
            latest: const [
              api.LatestWords(
                chatId: 10,
                botId: 'kanto',
                preview: 'The change preserves the window.',
              ),
              api.LatestWords(chatId: 9, preview: 'Three checks now run.'),
            ],
            attention: attention,
            running: running,
            currentChatId: 7,
            currentBotId: currentBotId,
            machineLabel: machine,
            onOpenChat: (chat) => calls.opened = chat,
            onNewChat: () {},
            onNewProjectChat: (id) => calls.newProject = id,
            onScheduled: () => calls.scheduled = true,
            onDashboard: () {},
            onSettings: () {},
            onMachine: () {},
            onNewBotChat: (bot) => calls.openedBot = bot,
            onNewBot: () {},
            onBotChoice: (_, _) {},
            onChatChoice: (chat, choice) => calls.chatChoice = (chat, choice),
            onCreateProject: () {},
          ),
        ),
      ),
    ),
  );
  return calls;
}

class _DrawerBridge extends FakeBridge {
  _DrawerBridge()
    : super(
        groups: _groups,
        machines: const [
          api.MachineSummary(id: 'm', label: 'desync', isDefault: true),
        ],
      ) {
    bots = [_bot('kanto', 'Research bot')];
    latest = const [
      api.LatestWords(chatId: 10, botId: 'kanto', preview: 'Old preview'),
    ];
  }

  int previewReads = 0;
  bool failPreview = false;
  String? fail;
  final actions = <String>[];

  @override
  Future<List<api.LatestWords>> latestWords(String machineId) async {
    previewReads++;
    if (failPreview) throw StateError('private test detail');
    return super.latestWords(machineId);
  }

  void _action(String name) {
    actions.add(name);
    if (fail == name) throw StateError('private test detail');
  }

  @override
  Future<int> createChat(String machineId, int? projectId) async {
    _action('chat');
    return super.createChat(machineId, projectId);
  }

  @override
  Future<int> createProject(String machineId, String title) async {
    _action('project');
    return super.createProject(machineId, title);
  }

  @override
  Future<List<String>> addChatBot(String machineId, int chatId, String botId) async {
    _action('open');
    return super.addChatBot(machineId, chatId, botId);
  }

  @override
  Future<void> deleteBot(String machineId, String id) async {
    _action('remove');
    return super.deleteBot(machineId, id);
  }
}

Future<void> _openHomeDrawer(WidgetTester tester, _DrawerBridge bridge) async {
  tester.view.physicalSize = const Size(390, 844);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(
      debugShowCheckedModeBanner: false,
      theme: kantoTheme(Brightness.dark),
      home: ChatsScreen(bridge: bridge, pendingSends: PendingSends()),
    ),
  );
  await tester.pumpAndSettle();
  await tester.tap(find.bySemanticsLabel('Open navigation'));
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('one failed drawer read retains data and retries quietly', (
    tester,
  ) async {
    final bridge = _DrawerBridge();
    await _openHomeDrawer(tester, bridge);
    await tester.tap(find.text('Bots'));
    await tester.pumpAndSettle();
    expect(find.text('Old preview'), findsOneWidget);
    bridge.failPreview = true;
    bridge.attention = const api.AttentionFeed(rows: [], count: 5);
    bridge.machineUpdates.add(
      const api.MachineUpdate.reconnecting(reason: 'private test detail'),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
    expect(find.text('Old preview'), findsOneWidget);
    expect(find.text('5'), findsOneWidget);
    expect(find.text('Offline'), findsNothing);
    expect(find.textContaining('private test detail'), findsNothing);

    final reads = bridge.previewReads;
    bridge.failPreview = false;
    bridge.latest = const [
      api.LatestWords(chatId: 10, botId: 'kanto', preview: 'New preview'),
    ];
    await tester.pump(const Duration(milliseconds: 500));
    await tester.pump();
    expect(bridge.previewReads, reads + 1);
    expect(find.text('New preview'), findsOneWidget);
    expect(find.text('Research bot'), findsOneWidget);
  });

  for (final (action, message) in [
    ('chat', "Couldn't create the chat. Try again."),
    ('project', "Couldn't save the project."),
    ('open', "Couldn't open the chat. Try again."),
    ('remove', "Couldn't remove the bot. Try again."),
  ]) {
    testWidgets('drawer $action failure shows one short toast', (tester) async {
      final bridge = _DrawerBridge()..fail = action;
      await _openHomeDrawer(tester, bridge);
      switch (action) {
        case 'chat':
          await tester.tap(_tap('New chat'));
        case 'project':
          await tester.tap(find.text('Projects'));
          await tester.pumpAndSettle();
          await tester.tap(_tap('Create project'));
          await tester.pumpAndSettle();
          await tester.enterText(find.byType(TextField).last, 'Reading');
          await tester.tap(find.text('Create'));
        case 'open':
          await tester.tap(find.text('Bots'));
          await tester.pumpAndSettle();
          await tester.tap(find.text('Research bot'));
          await tester.pumpAndSettle();
          await tester.tap(find.widgetWithText(TextButton, 'New chat'));
        case 'remove':
          await tester.tap(find.text('Bots'));
          await tester.pumpAndSettle();
          await tester.longPress(find.text('Research bot'));
          await tester.pumpAndSettle();
          await tester.tap(find.text('Remove'));
          await tester.pumpAndSettle();
          await tester.tap(find.widgetWithText(TextButton, 'Remove'));
      }
      await tester.pumpAndSettle();
      expect(bridge.actions, [if (action == 'open') 'chat', action]);
      expect(find.text(message), findsOneWidget);
      expect(find.textContaining('private test detail'), findsNothing);
      if (action == 'project') {
        await tester.tap(_tap('Create project'));
        await tester.pumpAndSettle();
        expect(find.text('Reading'), findsOneWidget);
        expect(find.text(message), findsNothing);
      }
    });
  }

  testWidgets('scaled navigation leaves the chat edge tappable', (
    tester,
  ) async {
    final preferences = PhonePreferences(FakeBridge());
    await preferences.load();
    await preferences.update(preferences.value!.copyWith(scale: 125));
    addTearDown(preferences.dispose);
    var closed = false;
    await tester.pumpWidget(
      PhonePreferencesScope(
        preferences: preferences,
        child: MaterialApp(
          home: DrawerShell(
            open: true,
            onClose: () => closed = true,
            onSettled: (_) {},
            drawer: const SizedBox.expand(),
            card: (_) => const SizedBox.expand(),
          ),
        ),
      ),
    );
    await tester.tapAt(const Offset(350, 300));
    expect(closed, isTrue);
  });

  testWidgets('only a fling above 450 overrides a below-half release', (
    tester,
  ) async {
    final settled = <bool>[];
    double progress = 0;
    await tester.pumpWidget(
      MaterialApp(
        home: DrawerShell(
          open: false,
          onClose: () {},
          onSettled: settled.add,
          drawer: const SizedBox.expand(),
          card: (value) {
            progress = value;
            return const SizedBox.expand();
          },
        ),
      ),
    );
    final drag = tester.widget<GestureDetector>(
      find.byType(GestureDetector).first,
    );
    for (final velocity in [450.0, 451.0]) {
      drag.onHorizontalDragStart!(
        DragStartDetails(globalPosition: Offset.zero),
      );
      drag.onHorizontalDragUpdate!(
        DragUpdateDetails(
          globalPosition: const Offset(80, 0),
          delta: const Offset(80, 0),
        ),
      );
      drag.onHorizontalDragEnd!(
        DragEndDetails(
          primaryVelocity: velocity,
          velocity: Velocity(pixelsPerSecond: Offset(velocity, 0)),
        ),
      );
      await tester.pumpAndSettle();
      expect(progress, velocity == 450 ? 0 : 1);
    }
    expect(settled, [true]);
  });

  test('row times step from seconds to the date', () {
    const now = 1_800_000_000;
    expect(relativeTime(null, now), '');
    expect(relativeTime(now - 40, now), '40s');
    expect(relativeTime(now - 12 * 60, now), '12m');
    expect(relativeTime(now - 3 * 3600, now), '3h');
    expect(relativeTime(now - 2 * 86400, now), '2d');
    expect(
      relativeTime(now - 30 * 86400, now),
      matches(RegExp(r'^\w{3} \d+$')),
    );
  });

  testWidgets('the drawer shows the bridge status glyphs', (tester) async {
    await _pump(tester, groups: const [
      api.ProjectGroup(projectId: null, title: 'Chats', chats: [
        api.ChatSummary(id: 1, title: 'Waiting chat', botIds: [], status: api.PhoneRowStatus.question),
        api.ChatSummary(id: 2, title: 'Unread chat', botIds: [], status: api.PhoneRowStatus.done),
      ]),
    ]);
    await tester.tap(find.text('Chats'));
    await tester.pumpAndSettle();
    expect(find.byTooltip('Needs an answer'), findsOneWidget);
    expect(find.byTooltip('New'), findsOneWidget);
  });

  testWidgets('opening unread chat marks it seen and keeps the divider', (tester) async {
    final bridge = FakeBridge()
      ..history = const api.ChatHistory(
        activeRun: null,
        nextBefore: null,
        rows: [
          api.ChatRow.user(id: 'm:10', text: 'Check the report.', attachments: [], steered: false),
          api.ChatRow.assistant(id: 'm:11', text: 'Ready to review.', streaming: false, finalAnswer: true),
        ],
      );
    await tester.pumpWidget(MaterialApp(home: ChatScreen(
      bridge: bridge,
      machineId: 'm',
      chatId: 1,
      title: 'Review',
      pendingSends: PendingSends(),
      openingChat: const api.ChatSummary(id: 1, title: 'Review', botIds: [], seenThrough: 10, lastMessageId: 11),
    )));
    await tester.pumpAndSettle();
    expect(bridge.seenChats, [('m', 1, 11)]);
    expect(find.text('New'), findsOneWidget);
  });

  testWidgets('the drawer reads like the mock, top to bottom', (tester) async {
    await _pump(tester);
    double top(String text) => tester.getTopLeft(find.text(text).first).dy;
    final order = [
      'Search',
      'New chat',
      'Scheduled',
      'Bots',
      'Research lab',
      'New project',
      'Find a project',
      'desync',
    ];
    for (var i = 1; i < order.length; i++) {
      expect(top(order[i - 1]) <= top(order[i]), isTrue, reason: order[i]);
    }
    // The overview shows each project's two newest chats.
    expect(find.text('Review the research pipeline'), findsOneWidget);
    expect(find.text('Sample-size guard review'), findsOneWidget);
    expect(find.text('Oldest lab chat'), findsNothing);
    expect(tester.getSize(_tap('New chat')).height, 44);
  });

  testWidgets('bot and group rows show latest-chat times and last words', (
    tester,
  ) async {
    final calls = await _pump(tester, running: {9});
    await tester.tap(find.text('Bots'));
    // The tap's frame starts the slide; the next one finishes it.
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(find.text('Kanto'), findsOneWidget);
    expect(find.text('12m'), findsOneWidget);
    expect(find.text('3h'), findsOneWidget);
    final rows = tester.widgetList<DrawerBotRow>(find.byType(DrawerBotRow));
    expect(rows.singleWhere((row) => row.name == 'Research').time, isEmpty);
    expect(
      tester.widget<Text>(find.text('Kanto')).style?.fontWeight,
      FontWeight.w500,
    );
    expect(find.text('The change preserves the window.'), findsOneWidget);
    expect(find.text('No chats yet'), findsOneWidget);
    // The group chat is working, so it says so instead of its last words.
    expect(find.text('Compare the source material'), findsOneWidget);
    expect(find.text('Working…'), findsOneWidget);
    expect(find.text('New bot'), findsOneWidget);
    await tester.tap(find.text('Kanto'));
    await tester.pumpAndSettle();
    expect(find.text('Search bot chats...'), findsOneWidget);
    expect(find.text('Compare the source material'), findsNothing);
    expect(tester.widgetList<DrawerChatRow>(find.byType(DrawerChatRow))
        .map((row) => row.title), ['Review the research pipeline', 'Kanto thread']);
    await tester.tap(find.text('New chat'));
    expect(calls.openedBot?.id, 'kanto');
  });

  testWidgets('missing bot and group times stay blank', (tester) async {
    await _pump(
      tester,
      groups: const [
        api.ProjectGroup(
          projectId: null,
          title: 'Chats',
          chats: [
            api.ChatSummary(
              id: 9,
              title: 'Group',
              botIds: ['kanto', 'research'],
            ),
          ],
        ),
      ],
    );
    await tester.tap(find.text('Bots'));
    await tester.pumpAndSettle();
    final rows = tester.widgetList<DrawerBotRow>(find.byType(DrawerBotRow));
    expect(rows.map((row) => row.time), everyElement(isEmpty));
  });

  testWidgets('the open bot stays selected before its last words arrive', (
    tester,
  ) async {
    await _pump(tester, currentBotId: 'research');
    await tester.tap(find.text('Bots'));
    await tester.pumpAndSettle();
    final rows = tester.widgetList<DrawerBotRow>(find.byType(DrawerBotRow));
    expect(rows.singleWhere((row) => row.name == 'Research').selected, isTrue);
    expect(rows.singleWhere((row) => row.name == 'Kanto').selected, isFalse);
  });

  testWidgets('project names use the mock weight, 500', (tester) async {
    await _pump(tester);
    expect(
      tester.widget<Text>(find.text('Research lab')).style?.fontWeight,
      FontWeight.w500,
    );
  });

  testWidgets('the machine icon follows the mock machine rule', (tester) async {
    await _pump(tester);
    expect(
      tester
          .widgetList<SidebarIcon>(find.byType(SidebarIcon))
          .where((icon) => icon.glyph == SidebarGlyph.laptop),
      hasLength(1),
    );
    await _pump(tester, machine: 'server');
    expect(
      tester
          .widgetList<SidebarIcon>(find.byType(SidebarIcon))
          .where((icon) => icon.glyph == SidebarGlyph.monitor),
      hasLength(1),
    );
  });

  testWidgets(
    'Chats keeps single-bot project chats and threads alongside group chats',
    (tester) async {
      await _pump(tester);
      await tester.tap(find.text('Chats'));
      await tester.pumpAndSettle();
      expect(find.text('Kanto thread'), findsOneWidget);
      expect(find.text('Compare the source material'), findsOneWidget);
      final row = tester
          .widgetList<DrawerChatRow>(find.byType(DrawerChatRow))
          .singleWhere((row) => row.title == 'Review the research pipeline');
      expect(row.selected, isTrue);
      expect(
        tester.widget<Text>(find.text(row.title)).style?.fontWeight,
        FontWeight.w400,
      );
    },
  );

  testWidgets('Chats uses secondary text and full text for the selected row', (
    tester,
  ) async {
    await _pump(tester);
    await tester.tap(find.text('Chats'));
    await tester.pumpAndSettle();
    expect(
      tester.widget<Text>(find.text('Sample-size guard review')).style?.color,
      KantoColors.dark.textSecondary,
    );
    expect(
      tester
          .widget<Text>(find.text('Review the research pipeline'))
          .style
          ?.color,
      KantoColors.dark.textPrimary,
    );
  });

  testWidgets('the Dashboard count shows only when something needs you', (
    tester,
  ) async {
    await _pump(tester);
    expect(find.byType(NeedsCount), findsNothing);
    await _pump(
      tester,
      attention: const api.AttentionFeed(rows: [], count: 16),
    );
    expect(find.text('16'), findsOneWidget);
  });

  testWidgets('chat rows show a spinner only while running', (tester) async {
    await _pump(tester, running: {8});
    await tester.tap(find.text('Chats'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(find.byType(RunningSpinner), findsOneWidget);
  });

  testWidgets('a project preview opens its chat', (tester) async {
    final calls = await _pump(tester);
    await tester.tap(find.text('Review the research pipeline'));
    expect(calls.opened?.id, 7);
  });

  testWidgets('search finds chats in every list, then clears', (tester) async {
    await _pump(tester);
    await tester.tap(find.text('Search'));
    await tester.pumpAndSettle();
    expect(find.text('Type at least 2 characters'), findsOneWidget);
    await tester.enterText(find.byType(TextField), 'unfiled');
    await tester.pumpAndSettle();
    expect(find.text('Unfiled chat'), findsOneWidget);
    expect(find.text('1 match'), findsOneWidget);
    expect(find.text('Review the research pipeline'), findsNothing);
    await tester.tap(_tap('Clear search'));
    await tester.pumpAndSettle();
    expect(find.text('Type at least 2 characters'), findsOneWidget);
    await tester.tap(_tap('Close search'));
    await tester.pumpAndSettle();
    expect(find.text('Scheduled'), findsOneWidget);
  });

  testWidgets('an empty project page starts a chat there; Back returns', (
    tester,
  ) async {
    final calls = await _pump(tester);
    await tester.tap(find.text('Find a project'));
    await tester.pumpAndSettle();
    expect(find.text('Projects'), findsWidgets);
    await tester.tap(find.text('Empty project'));
    await tester.pumpAndSettle();
    expect(find.text('No chats yet'), findsOneWidget);
    await tester.tap(find.text('New chat in Empty project'));
    expect(calls.newProject, 2);
    // Starting the chat leaves the pages.
    await tester.pumpAndSettle();
    expect(find.text('No chats yet'), findsNothing);
    await tester.tap(find.text('Find a project'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Research lab').last);
    await tester.pumpAndSettle();
    expect(find.text('Oldest lab chat'), findsOneWidget);
    // Back from a project returns to the list of projects.
    await tester.tap(_tap('Back to navigation'));
    await tester.pumpAndSettle();
    expect(find.text('Oldest lab chat'), findsNothing);
    expect(find.text('Empty project'), findsOneWidget);
    await tester.tap(_tap('Back to navigation'));
    await tester.pumpAndSettle();
    expect(find.text('Scheduled'), findsOneWidget);
  });

  testWidgets('a held chat opens a sheet without Cancel; Move stays inside', (
    tester,
  ) async {
    final calls = await _pump(tester);
    await tester.longPress(find.text('Review the research pipeline'));
    await tester.pumpAndSettle();
    expect(find.text('Rename'), findsOneWidget);
    expect(find.text('Delete'), findsOneWidget);
    expect(find.text('Cancel'), findsNothing);
    await tester.tap(find.text('Move'));
    await tester.pumpAndSettle();
    expect(find.text('Move Review the research pipeline'), findsOneWidget);
    expect(find.text('Back'), findsOneWidget);
    await tester.tap(find.text('Empty project').last);
    await tester.pumpAndSettle();
    final (chat, choice) = calls.chatChoice!;
    expect(chat.id, 7);
    expect((choice as MoveChat).projectId, 2);
  });

  testWidgets('Scheduled uses its navigation callback', (tester) async {
    final calls = await _pump(tester);
    await tester.tap(find.text('Scheduled'));
    expect(calls.scheduled, isTrue);
  });
}
