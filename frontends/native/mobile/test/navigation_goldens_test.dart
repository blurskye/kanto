import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/chat/chat_screen.dart';
import 'package:kanto/src/chat/pending_sends.dart';
import 'package:kanto/src/chats/chats_screen.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/sidebar/bot_page.dart';
import 'package:kanto/src/sidebar/drawer_shell.dart';
import 'package:kanto/src/sidebar/relative_time.dart';
import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';
import 'support/golden_fonts.dart';

// The phone reference shots are 390x844 CSS pixels; these draw the app's own
// Inter, as the mock does.
const _phone = Size(390, 844);

const _runtime = api.ChatRuntime(
  agentId: 'main',
  providerId: 'test',
  modelId: 'model',
  effort: 'default',
  access: api.AccessChoice.workspaceWrite,
);

const _hint = 'Connect a model provider in Settings to start chatting.';

Future<void> _phoneSurface(
  WidgetTester tester,
  Brightness brightness,
  Widget home,
) async {
  tester.view.physicalSize = _phone;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  await tester.pumpWidget(
    MaterialApp(
      debugShowCheckedModeBanner: false,
      theme: kantoTheme(brightness),
      home: home,
    ),
  );
  await tester.pump();
  await tester.pump();
  // Faces and spinners keep the tree busy, so no pumpAndSettle.
  await tester.pump(const Duration(milliseconds: 600));
}

api.BotInfo _bot(String id, String name, String seed) => api.BotInfo(
  id: id,
  name: name,
  icon: '',
  avatarSeed: seed,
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

/// The machine of the mock's phone shots: three projects, two bots and a
/// group chat, sixteen things waiting.
FakeBridge _workspace() {
  final now = nowSeconds();
  api.ChatSummary chat(
    int id,
    String title,
    int ago, {
    List<String> bots = const [],
    String? run,
    api.PhoneRowStatus? status,
    api.PhoneRowStatus? botStatus,
  }) => api.ChatSummary(
    id: id,
    title: title,
    botIds: bots,
    updatedAt: now - ago,
    runningRunId: run,
    status: status,
    botStatus: botStatus ?? status,
  );
  return FakeBridge(
      machines: const [
        api.MachineSummary(id: 'm1', label: 'desync', isDefault: true),
      ],
      groups: [
        api.ProjectGroup(
          projectId: 1,
          title: 'Research lab',
          chats: [
            chat(6, 'Sample-size guard review', 30),
            chat(12, 'Review the research pipeline', 60, status: api.PhoneRowStatus.question),
          ],
        ),
        api.ProjectGroup(
          projectId: 2,
          title: 'Kanto',
          chats: [chat(5, 'Refine the reading experience', 120, status: api.PhoneRowStatus.done)],
        ),
        const api.ProjectGroup(projectId: 3, title: 'Personal', chats: []),
        api.ProjectGroup(
          projectId: null,
          title: 'Chats',
          chats: [
            chat(
              9,
              'Compare the source material',
              180,
              bots: ['kanto', 'research'],
              status: api.PhoneRowStatus.failed,
            ),
            chat(10, 'Kanto', 12 * 60, bots: ['kanto']),
            chat(
              11,
              'Research companion',
              5 * 60 + 20,
              bots: ['research'],
              run: 'r1',
              botStatus: api.PhoneRowStatus.ask,
            ),
          ],
        ),
      ],
    )
    ..runtime = _runtime
    ..bots = [
      _bot('kanto', 'Kanto', 'kanto'),
      _bot('research', 'Research companion', 'research-companion'),
    ]
    ..latest = const [
      api.LatestWords(
        chatId: 10,
        botId: 'kanto',
        preview:
            'The change preserves the existing window size and reading position.',
      ),
      api.LatestWords(
        chatId: 11,
        botId: 'research',
        preview: 'Reading the sources.',
      ),
      api.LatestWords(
        chatId: 9,
        preview: 'Three checks now run before anything is merged.',
      ),
    ]
    ..attention = const api.AttentionFeed(rows: [], count: 16);
}

Future<void> _openDrawer(WidgetTester tester) async {
  await tester.pump(const Duration(milliseconds: 300));
  await tester.tap(find.bySemanticsLabel('Open navigation'));
  await tester.pump();
  expect(
    tester.widget<DrawerShell>(find.byType(DrawerShell)).open,
    isTrue,
    reason: 'the menu tap did not open the drawer',
  );
  // The drawer's motion takes 150ms.
  await tester.pump(const Duration(milliseconds: 400));
}

void main() {
  setUpAll(loadPhoneFonts);

  for (final brightness in Brightness.values) {
    final mode = brightness.name;

    testWidgets('navigation drawer open ($mode)', (tester) async {
      await _phoneSurface(
        tester,
        brightness,
        ChatsScreen(bridge: _workspace(), pendingSends: PendingSends()),
      );
      await _openDrawer(tester);
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/drawer_$mode.png'),
      );
    });

    testWidgets('navigation drawer bots ($mode)', (tester) async {
      await _phoneSurface(
        tester,
        brightness,
        ChatsScreen(bridge: _workspace(), pendingSends: PendingSends()),
      );
      await _openDrawer(tester);
      await tester.tap(find.text('Bots'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
      expect(find.text('12m'), findsOneWidget);
      expect(find.text('5m'), findsOneWidget);
      expect(find.text('3m'), findsOneWidget);
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/drawer_bots_$mode.png'),
      );
      await tester.tap(find.byKey(const ValueKey('bot-kanto')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
      if (autoUpdateGoldenFiles) {
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/capture_drawer_bot_chats_$mode.png'),
        );
      }
    });

    testWidgets('bot form safety ($mode)', (tester) async {
      final bridge = _workspace()
        ..agentChoices = const [
          api.AgentChoice(
            id: 'main',
            name: 'Main',
            isMainAgent: true,
            isSubagent: false,
            defaultEffort: '',
            defaultEffortLabel: '',
          ),
        ]
        ..modelChoices = const [
          api.ProviderModels(
            providerId: 'deepseek',
            accountId: 'local',
            accountLabel: 'DeepSeek',
            ready: true,
            models: [
              api.ModelChoice(
                id: 'flash',
                label: 'DeepSeek V4.1 Flash',
                protocol: api.PhoneModelProtocol.openAiCompatible,
                supportsForcedToolChoice: false,
                efforts: [],
                speedVariants: [],
              ),
            ],
          ),
        ]
        ..botScopeRowsValue = const [
          api.BotScopeRow(
            key: 'project:lab',
            title: 'Research lab',
            meta: 'Changes files and pushes',
          ),
          api.BotScopeRow(
            key: 'commands',
            title: 'Run commands',
            meta: 'Anything it runs',
          ),
          api.BotScopeRow(
            key: 'secret:GITHUB_TOKEN',
            title: 'GITHUB_TOKEN',
            meta: 'Reads this secret',
          ),
          api.BotScopeRow(
            key: 'messages',
            title: 'Post on its own',
            meta: 'Messages its chats without being asked',
          ),
        ];
      const bot = api.BotInfo(
        id: 'kanto',
        name: 'Kanto',
        icon: '',
        avatarSeed: 'kanto',
        instructions: '',
        agentId: 'main',
        provider: 'deepseek',
        model: 'flash',
        effort: '',
        engine: api.BotEngine.sandbox(network: true),
        askFirst: ['project:lab', 'messages'],
        secrets: ['GITHUB_TOKEN'],
        projects: api.BotProjects.chosen(
          grants: [api.BotGrant(projectId: 'lab', live: true)],
        ),
        revision: 1,
      );
      await _phoneSurface(
        tester,
        brightness,
        Scaffold(
          appBar: AppBar(title: const Text('Kanto')),
          body: Builder(
            builder: (context) => TextButton(
              onPressed: () => showBotPage(
                context, bridge: bridge, machineId: 'm1', bot: bot,
              ),
              child: const Text('Edit bot'),
            ),
          ),
        ),
      );
      await tester.tap(find.text('Edit bot'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 600));
      await tester.scrollUntilVisible(
        find.byKey(const ValueKey('messages')),
        150,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.pump();
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_bot_form_safety_$mode.png'),
      );
    });

    testWidgets('navigation drawer chats ($mode)', (tester) async {
      await _phoneSurface(
        tester,
        brightness,
        ChatsScreen(bridge: _workspace(), pendingSends: PendingSends()),
      );
      await _openDrawer(tester);
      await tester.tap(find.text('Chats'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/drawer_chats_$mode.png'),
      );
    });

    testWidgets('navigation drawer half open ($mode)', (tester) async {
      await _phoneSurface(
        tester,
        brightness,
        ChatsScreen(bridge: _workspace(), pendingSends: PendingSends()),
      );
      await tester.pump(const Duration(milliseconds: 300));
      // Dragging about half the drawer's width, and holding: the page follows
      // the finger.
      final gesture = await tester.startGesture(const Offset(40, 420));
      await gesture.moveBy(const Offset(90, 0));
      await gesture.moveBy(const Offset(90, 0));
      await tester.pump();
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/drawer_half_$mode.png'),
      );
      await gesture.up();
      await tester.pump(const Duration(milliseconds: 400));
    });

    testWidgets('slash suggestions ($mode)', (tester) async {
      final shadows = debugDisableShadows;
      debugDisableShadows = false;
      addTearDown(() => debugDisableShadows = shadows);
      await _phoneSurface(
        tester,
        brightness,
        ChatScreen(
          bridge:
              FakeBridge(
                  history: const api.ChatHistory(
                    rows: [],
                    nextBefore: null,
                    activeRun: null,
                  ),
                )
                ..runtime = _runtime
                ..draftText = '/p',
          machineId: 'm1',
          chatId: 3,
          title: 'New chat',
          pendingSends: PendingSends(),
          greetingHint: _hint,
          onNewChat: () {},
        ),
      );
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/phone_slash_suggestions_$mode.png'),
      );
      debugDisableShadows = shadows;
    });

    testWidgets('empty chat greeting ($mode)', (tester) async {
      await _phoneSurface(
        tester,
        brightness,
        ChatScreen(
          bridge: FakeBridge(
            history: const api.ChatHistory(
              rows: [],
              nextBefore: null,
              activeRun: null,
            ),
          )..runtime = _runtime,
          machineId: 'm1',
          chatId: 3,
          title: 'New chat',
          pendingSends: PendingSends(),
          greetingHint: _hint,
          onNewChat: () {},
        ),
      );
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/home_$mode.png'),
      );
    });
  }
}
