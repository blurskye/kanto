import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:url_launcher_platform_interface/url_launcher_platform_interface.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/theme.dart';
import 'package:kanto/src/phone_focus.dart';
import 'package:kanto/src/chat/chat_screen.dart';
import 'package:kanto/src/chat/pending_sends.dart';
import 'package:kanto/src/workspace/workspace_panel.dart';
import 'package:kanto/src/workspace/terminal_screen.dart';
import 'package:kanto/src/workspace/terminal.dart';
import 'package:kanto/src/workspace/tool_style.dart';
import 'package:kanto/src/workspace/code_controller.dart';

import 'support/fake_bridge.dart';

class _Launcher extends UrlLauncherPlatform {
  final requests = <(String, PreferredLaunchMode)>[];
  @override
  get linkDelegate => null;
  @override
  Future<bool> launchUrl(String url, LaunchOptions options) async {
    requests.add((url, options.mode));
    return true;
  }
}

class ToolsBridge extends FakeBridge {
  ToolsBridge()
    : super(
        groups: const [
          api.ProjectGroup(
            projectId: 1,
            title: 'Research',
            chats: [api.ChatSummary(id: 1, title: 'Research chat', botIds: [])],
          ),
        ],
      );

  int projectReads = 0;
  bool missFirstProjectRead = false;

  @override
  Future<List<api.ProjectGroup>> listChats(String machineId) async {
    if (++projectReads == 1 && missFirstProjectRead) {
      throw StateError('RAW PROJECT READ');
    }
    return super.listChats(machineId);
  }

  final browser = StreamController<api.PhoneBrowserUpdate>.broadcast();
  final inputs = <String>[];
  final fileSaves = <String>[];
  bool conflict = false;
  int terminalReads = 0;
  bool failTerminalRead = false;
  bool failInput = false;
  int directoryReads = 0;
  bool failDirectory = false;
  bool failOpen = false;
  bool failCheckout = false;
  final openedFiles = <String>[];
  bool failBrowserInput = false;
  final browserInputs = <(api.PhoneBrowserAction, String)>[];
  final starts = <String>[];

  // Opt-in navigation for screenshot fixtures; the browser itself owns Recent.
  bool recordBrowserHistory = false;
  final browserHistory = <String>['about:blank'];
  int browserPosition = 0;

  api.PhoneBrowserView browserView = api.PhoneBrowserView(
    session: BigInt.from(41),
    url: 'about:blank',
    title: '',
    lease: Uint8List(16),
    tabs: const [
      api.PhoneBrowserTab(id: 1, url: 'about:blank', title: '', active: true),
    ],
  );
  @override
  Future<api.PhoneBrowserView> phoneBrowserControl(
    String machineId,
    bool take,
    List<int> lease, {
    String profile = 'sandbox',
  }) async => browserView;
  @override
  Future<api.PhoneBrowserView> phoneBrowserInput(
    String machineId,
    List<int> lease,
    api.PhoneBrowserAction action, {
    String profile = 'sandbox',
    String text = '',
    double x = 0,
    double y = 0,
  }) async {
    browserInputs.add((action, text));
    if (failBrowserInput) throw StateError('Private browser detail');
    if (recordBrowserHistory &&
        (action == api.PhoneBrowserAction.navigate ||
            action == api.PhoneBrowserAction.back ||
            action == api.PhoneBrowserAction.forward)) {
      if (action == api.PhoneBrowserAction.navigate) {
        browserHistory.removeRange(browserPosition + 1, browserHistory.length);
        browserHistory.add(text);
        browserPosition++;
      } else if (action == api.PhoneBrowserAction.back && browserPosition > 0) {
        browserPosition--;
      } else if (action == api.PhoneBrowserAction.forward &&
          browserPosition + 1 < browserHistory.length) {
        browserPosition++;
      }
      final url = browserHistory[browserPosition];
      final title = url == 'about:blank' ? '' : 'Web browser';
      browserView = api.PhoneBrowserView(
        session: BigInt.one,
        url: url,
        title: title,
        lease: browserView.lease,
        agentGrant: 'none',
        tabs: [
          api.PhoneBrowserTab(
            id: 1,
            url: url,
            title: title,
            active: true,
            canGoBack: browserPosition > 0,
            canGoForward: browserPosition + 1 < browserHistory.length,
          ),
        ],
      );
      browser.add(api.PhoneBrowserUpdate.view(view: browserView));
      return browserView;
    }
    final id = int.tryParse(text);
    final tabs = [
      for (final tab in browserView.tabs)
        if (action != api.PhoneBrowserAction.closeTab || tab.id != id)
          api.PhoneBrowserTab(
            id: tab.id,
            url: tab.url,
            title: tab.title,
            active: action == api.PhoneBrowserAction.selectTab
                ? tab.id == id
                : false,
          ),
      if (action == api.PhoneBrowserAction.newTab)
        api.PhoneBrowserTab(
          id: browserView.tabs.length + 1,
          url: 'about:blank',
          title: '',
          active: true,
        ),
    ];
    browserView = api.PhoneBrowserView(
      session: BigInt.from(41),
      url: 'about:blank',
      title: '',
      lease: Uint8List(16),
      tabs: tabs,
    );
    browser.add(api.PhoneBrowserUpdate.view(view: browserView));
    return browserView;
  }

  final sizes = <(int, int)>[];
  final checkouts = <String>[];
  String source = 'original';
  String fileName = 'main.dart';
  @override
  Future<api.ChatHistory> openChat(String machineId, int chatId) async =>
      const api.ChatHistory(
        rows: [
          api.ChatRow.question(
            id: 'question-row',
            questionId: 'question-1',
            runId: 'run-1',
            answers: [],
            prompts: [
              api.QuestionPrompt(
                text: 'Which split should I use?',
                kind: api.PromptKind.text,
                options: [],
                multiSelect: false,
                allowOther: false,
              ),
            ],
            status: api.PhoneQuestionStatus.stopped,
          ),
        ],
        nextBefore: null,
        activeRun: null,
      );
  api.PhoneTerminalView terminal = api.PhoneTerminalView(
    sessionId: 'terminal',
    nextSequence: BigInt.one,
    rows: [terminalCells('real output')],
    cursorVisible: true,
    cursorRow: 0,
    cursorCol: 0,
    running: true,
  );

  @override
  Stream<api.PhoneBrowserUpdate> phoneWatchBrowser(
    String machineId, {
    String profile = 'sandbox',
  }) => browser.stream;
  @override
  Future<api.PhoneDirectory> phoneFiles(
    String machineId,
    int chatId,
    String path,
  ) async {
    directoryReads++;
    if (failDirectory) throw StateError('Private directory detail');
    return api.PhoneDirectory(
      entries: [api.PhoneFileEntry(name: fileName, directory: false)],
      truncated: false,
    );
  }

  @override
  Future<api.PhoneFile> phoneOpenFile(
    String machineId,
    int chatId,
    String path,
  ) async {
    openedFiles.add(path);
    if (failOpen) throw StateError('Private file detail');
    return api.PhoneFile(
      directoryId: 'project',
      path: path,
      revision: 'revision',
      content: source,
    );
  }

  @override
  Future<api.PhoneFile> phoneSaveFile(
    String machineId,
    int chatId,
    api.PhoneFile file,
  ) async {
    if (conflict) throw StateError('The file changed on the machine.');
    fileSaves.add(file.content);
    return file;
  }

  @override
  Future<api.PhoneTerminalView> phoneStartTerminal(
    String machineId,
    int chatId,
    String operationId,
    int cols,
    int rows,
  ) async {
    starts.add(operationId);
    return terminal;
  }

  @override
  Future<api.PhoneTerminalView> phoneReadTerminal(
    String machineId,
    int chatId,
    String sessionId,
  ) async {
    terminalReads++;
    if (failTerminalRead) throw StateError('Private terminal read detail');
    return terminal;
  }

  @override
  Future<api.PhoneTerminalView> phoneTerminalInput(
    String machineId,
    int chatId,
    String sessionId,
    BigInt sequence,
    String text, {
    bool close = false,
  }) async {
    inputs.add(close ? 'close' : text);
    if (!close && failInput) throw StateError('Private input detail');
    return terminal;
  }

  @override
  Future<api.PhoneTerminalView> phoneResizeTerminal(
    String machineId,
    int chatId,
    String sessionId,
    BigInt sequence,
    int cols,
    int rows,
  ) async {
    sizes.add((cols, rows));
    return terminal;
  }

  @override
  Future<api.PhoneCheckout> phoneCheckout(String machineId, int chatId) async =>
      const api.PhoneCheckout(
        branch: 'main',
        path: '/project',
        branches: [
          api.PhoneBranch(name: 'main', objectId: 'main-tip'),
          api.PhoneBranch(name: 'feature', objectId: 'feature-tip'),
        ],
        worktrees: ['/project', '/project-feature'],
      );
  @override
  Future<void> phoneSelectCheckout(
    String machineId,
    int chatId, {
    api.PhoneBranch? branch,
    String? worktree,
  }) async {
    checkouts.add(branch?.name ?? worktree!);
    if (failCheckout) throw StateError('Private checkout detail');
  }

  List<api.PhoneWorker> phoneWorkers = const [
    api.PhoneWorker(
      runId: 'child-run',
      chatId: 8,
      name: 'Sisyphus',
      assignment: 'Verify tests',
      status: 'Done',
      active: false,
    ),
  ];
  bool failWorkerRead = false;
  bool failStop = false;
  int workerReads = 0;

  @override
  Future<List<api.PhoneWorker>> phoneSubagents(
    String machineId,
    int chatId,
  ) async {
    workerReads++;
    if (failWorkerRead) throw StateError('Private worker read detail');
    return phoneWorkers;
  }

  @override
  Future<void> stopRun(String machineId, String runId) async {
    await super.stopRun(machineId, runId);
    if (failStop) throw StateError('Private stop detail');
  }
}

/// Visit a page through the address field, then go back to the new tab.
Future<void> seedBrowserRecent(WidgetTester tester, ToolsBridge bridge) async {
  bridge.recordBrowserHistory = true;
  bridge.browser.add(api.PhoneBrowserUpdate.view(view: bridge.browserView));
  await tester.pumpAndSettle();
  await tester.enterText(
    find.byType(TextField).first, 'https://en.wikipedia.org/wiki/Web_browser',
  );
  await tester.testTextInput.receiveAction(TextInputAction.go);
  await tester.pumpAndSettle();
  expect(bridge.browserView.title, 'Web browser');
  await tester.tap(find.byTooltip('Back'));
  await tester.pumpAndSettle();
  expect(bridge.browserView.url, 'about:blank');
  expect(bridge.browserHistory, hasLength(2));
}

List<api.PhoneTerminalCell> terminalCells(String text, {int? foreground}) => [
  for (final char in text.runes)
    api.PhoneTerminalCell(
      text: String.fromCharCode(char),
      wide: false,
      continuation: false,
      foreground: foreground,
      bold: false,
      dim: false,
      italic: false,
      underline: false,
      inverse: false,
    ),
];

Future<void> surface(WidgetTester tester, Widget child) async {
  tester.view.physicalSize = const Size(390, 844);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(theme: kantoTheme(Brightness.dark), home: child),
  );
  await tester.pumpAndSettle();
}

Future<void> workspace(WidgetTester tester, ToolsBridge bridge) =>
    surface(tester, WorkspacePanel(bridge: bridge, machineId: 'a', chatId: 1));

Future<void> _openTerminal(WidgetTester tester, ToolsBridge bridge) async {
  await surface(
    tester,
    Scaffold(
      body: PhoneTerminal(bridge: bridge, machineId: 'a', chatId: 1),
    ),
  );
  await tester.tap(find.text('Open Terminal'));
  await tester.pumpAndSettle();
}

Future<void> _openEditor(WidgetTester tester, ToolsBridge bridge) async {
  await workspace(tester, bridge);
  await tester.tap(find.text('Editor'));
  await tester.pumpAndSettle();
  await tester.tap(find.byTooltip('Open file'));
  await tester.pumpAndSettle();
  await tester.tap(find.text('main.dart'));
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('Project tools become usable after a quiet read retry', (
    tester,
  ) async {
    final bridge = ToolsBridge()..missFirstProjectRead = true;
    await workspace(tester, bridge);
    expect(bridge.projectReads, 1);
    expect(find.textContaining('RAW PROJECT READ'), findsNothing);
    await tester.tap(find.text('Terminal'));
    expect(find.text('Open a tool'), findsOneWidget);
    await tester.pump(const Duration(seconds: 1));
    expect(bridge.projectReads, 2);
    await tester.tap(find.text('Terminal'));
    await tester.pumpAndSettle();
    expect(find.text('Open Terminal'), findsOneWidget);
  });

  testWidgets('pane keys move to the visible tools bar and back', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Editor'));
    await tester.pumpAndSettle();
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyJ);
    await tester.pump();
    final bar = tester
        .element(find.byTooltip('Tools, 1 open'))
        .findAncestorWidgetOfExactType<PhoneFocusRegion>();
    expect(
      FocusManager.instance.primaryFocus!.context!
          .findAncestorWidgetOfExactType<PhoneFocusRegion>(),
      same(bar),
    );
    await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.pump();
    expect(
      FocusManager.instance.primaryFocus!.context!
          .findAncestorWidgetOfExactType<PhoneFocusRegion>(),
      isNot(same(bar)),
    );
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('reader keys scroll the transcript without editing the draft', (
    tester,
  ) async {
    final bridge = FakeBridge(
      history: api.ChatHistory(
        rows: [
          for (var i = 0; i < 30; i++)
            api.ChatRow.user(
              steered: false,
              id: 'm:$i',
              text: 'Message $i',
              attachments: const [],
            ),
        ],
        nextBefore: null,
        activeRun: null,
      ),
    );
    await surface(
      tester,
      ChatScreen(
        bridge: bridge,
        machineId: 'a',
        chatId: 1,
        title: 'Chat',
        pendingSends: PendingSends(),
      ),
    );
    final scroll = tester
        .widget<ListView>(find.byType(ListView).first)
        .controller!;
    await tester.sendKeyEvent(LogicalKeyboardKey.keyG);
    await tester.pumpAndSettle();
    expect(scroll.offset, scroll.position.maxScrollExtent);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyJ);
    expect(scroll.offset, lessThan(scroll.position.maxScrollExtent));
    await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
    expect(scroll.offset, scroll.position.maxScrollExtent);
    await tester.tap(find.byKey(const ValueKey('composer-field')));
    await tester.sendKeyEvent(LogicalKeyboardKey.keyJ);
    expect(scroll.offset, scroll.position.maxScrollExtent);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('list keys move between tool choices', (tester) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyJ);
    await tester.pump();
    final first = FocusManager.instance.primaryFocus;
    await tester.sendKeyEvent(LogicalKeyboardKey.keyJ);
    await tester.pump();
    expect(FocusManager.instance.primaryFocus, isNot(same(first)));
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('pane keys stay inside the open tools sheet', (tester) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Editor'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Tools, 1 open'));
    await tester.pumpAndSettle();
    await tester.sendKeyEvent(LogicalKeyboardKey.tab);
    await tester.pump();
    final owner = FocusManager.instance.primaryFocus!.enclosingScope;
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.pump();
    expect(FocusManager.instance.primaryFocus!.enclosingScope, same(owner));
    expect(find.byType(BottomSheet), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('pane keys keep an editor selection and composition', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Editor'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Open file'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('main.dart'));
    await tester.pumpAndSettle();
    final field = find.byType(EditableText).last;
    await tester.tap(field);
    final editor = tester.widget<EditableText>(field);
    editor.controller.value = editor.controller.value.copyWith(
      selection: const TextSelection(baseOffset: 0, extentOffset: 3),
      composing: const TextRange(start: 0, end: 3),
    );
    final focus = FocusManager.instance.primaryFocus;
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyJ);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.pump();
    expect(FocusManager.instance.primaryFocus, same(focus));
    expect(editor.controller.selection.isCollapsed, isFalse);
    expect(editor.controller.value.composing.isCollapsed, isFalse);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('More opens the loaded page in the system browser', (
    tester,
  ) async {
    final previous = UrlLauncherPlatform.instance;
    final launcher = _Launcher();
    UrlLauncherPlatform.instance = launcher;
    addTearDown(() => UrlLauncherPlatform.instance = previous);
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Browser'));
    await tester.pumpAndSettle();
    bridge.browser.add(
      api.PhoneBrowserUpdate.view(
        view: api.PhoneBrowserView(
          session: BigInt.from(41),
          url: 'https://example.com/research',
          title: 'Research',
          tabs: const [],
          lease: Uint8List(16),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('More'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Open in system browser'));
    await tester.pumpAndSettle();
    expect(launcher.requests, [
      ('https://example.com/research', PreferredLaunchMode.externalApplication),
    ]);
    expect(find.byType(BottomSheet), findsNothing);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('More leaves browser link actions out for a blank page', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Browser'));
    await tester.pumpAndSettle();
    bridge.browser.add(api.PhoneBrowserUpdate.view(view: bridge.browserView));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('More'));
    await tester.pumpAndSettle();
    expect(find.text('Copy link'), findsNothing);
    expect(find.text('Open in system browser'), findsNothing);
    expect(find.text('Close tab'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('Loaded pages show Reload; typing shows Clear', (tester) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Browser'));
    await tester.pumpAndSettle();
    bridge.browser.add(
      api.PhoneBrowserUpdate.view(
        view: api.PhoneBrowserView(
          session: BigInt.from(41),
          url: 'https://example.com',
          title: 'Example',
          tabs: const [],
          lease: Uint8List(16),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.byTooltip('Reload'), findsOneWidget);
    expect(find.byTooltip('Clear'), findsNothing);
    await tester.enterText(find.byType(TextField), 'example.org');
    await tester.pumpAndSettle();
    expect(find.byTooltip('Reload'), findsNothing);
    expect(find.byTooltip('Clear'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets(
    'Terminal keeps output and recovers silently after a read fails',
    (tester) async {
      final bridge = ToolsBridge()..failTerminalRead = true;
      await _openTerminal(tester, bridge);
      await tester.pump(const Duration(milliseconds: 500));
      expect(find.bySemanticsLabel('real output'), findsOneWidget);
      expect(find.textContaining('Private terminal'), findsNothing);
      expect(bridge.terminalReads, 1);
      bridge.failTerminalRead = false;
      bridge.terminal = api.PhoneTerminalView(
        sessionId: 'terminal',
        nextSequence: BigInt.one,
        rows: [terminalCells('new output')],
        cursorVisible: false,
        cursorRow: 0,
        cursorCol: 0,
        running: true,
      );
      await tester.pump(const Duration(seconds: 1));
      await tester.pump();
      expect(find.bySemanticsLabel('new output'), findsOneWidget);
      expect(bridge.terminalReads, 2);
      await tester.pumpWidget(const SizedBox());
      await bridge.browser.close();
    },
  );

  testWidgets('An uncertain terminal write is not replayed', (tester) async {
    final bridge = ToolsBridge()..failInput = true;
    await _openTerminal(tester, bridge);
    await tester.tap(find.text('Ctrl C'));
    await tester.pump();
    await tester.pump();
    expect(
      find.text('Close and reopen Terminal before sending more input.'),
      findsOneWidget,
    );
    expect(find.textContaining('Private input'), findsNothing);
    expect(find.bySemanticsLabel('real output'), findsOneWidget);
    bridge.failInput = false;
    await tester.pump(const Duration(seconds: 1));
    await tester.tap(find.text('Tab'));
    await tester.pump();
    expect(bridge.inputs, ['\x03']);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('Terminal keeps final output without a bridge label', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    bridge.terminal = api.PhoneTerminalView(
      sessionId: 'terminal',
      nextSequence: BigInt.one,
      rows: [terminalCells('last output')],
      cursorVisible: false,
      cursorRow: 0,
      cursorCol: 0,
      running: false,
      detail: 'Exited · exit 2',
    );
    await surface(
      tester,
      Scaffold(
        body: PhoneTerminal(bridge: bridge, machineId: 'a', chatId: 1),
      ),
    );
    await tester.tap(find.text('Open Terminal'));
    await tester.pumpAndSettle();
    expect(find.bySemanticsLabel('last output'), findsOneWidget);
    expect(find.text('Exited · exit 2'), findsNothing);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('Project tools are disabled without a project', (tester) async {
    await surface(
      tester,
      WorkspacePanel(bridge: FakeBridge(), machineId: 'a', chatId: 1),
    );
    expect(find.text('Open a tool'), findsOneWidget);
    final rows = [
      for (final tool in ['Browser', 'Terminal', 'Editor', 'Subagents'])
        tester.getTopLeft(find.text(tool)).dy,
    ];
    expect(rows, orderedEquals([...rows]..sort()));
    await tester.tap(find.text('Terminal'));
    await tester.pump(const Duration(milliseconds: 200));
    expect(
      find.text('Open a project to use the terminal and editor.'),
      findsOneWidget,
    );
    await tester.pump(const Duration(seconds: 2));
    await tester.pumpAndSettle();
    expect(find.text('Open Terminal'), findsNothing);
    await tester.tap(find.text('Editor'));
    await tester.pump(const Duration(seconds: 2));
    await tester.pumpAndSettle();
    expect(find.byTooltip('Open file'), findsNothing);
    expect(find.text('Open a tool'), findsOneWidget);
    expect(find.byTooltip('More'), findsNothing);
  });

  testWidgets('Explorer opens below the tabs, not in a sheet', (tester) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Editor'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Open file'));
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsNothing);
    expect(tester.getTopLeft(find.text('main.dart')).dy, greaterThan(52));
    expect(tester.getTopLeft(find.text('main.dart')).dy, lessThan(260));
    await tester.tap(find.text('main.dart'));
    await tester.pumpAndSettle();
    expect(find.text('original'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('Tools opens independent terminals and real browser tabs', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Terminal'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Open Terminal'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Tools, 1 open'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Terminal').last);
    await tester.pumpAndSettle();
    expect(find.text('Terminal 2'), findsOneWidget);
    await tester.tap(find.text('Open Terminal'));
    await tester.pumpAndSettle();
    expect(bridge.starts.toSet(), hasLength(2));
    await tester.tap(find.byTooltip('Tools, 2 open'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Browser').last);
    await tester.pumpAndSettle();
    bridge.browser.add(api.PhoneBrowserUpdate.view(view: bridge.browserView));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Tools, 3 open'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Browser').last);
    await tester.pumpAndSettle();
    expect(bridge.browserInputs, contains((api.PhoneBrowserAction.newTab, '')));
    await tester.tap(find.byTooltip('Tools, 4 open'));
    await tester.pumpAndSettle();
    expect(find.text('New tab'), findsNWidgets(2));
    await tester.tap(find.text('New tab').first);
    await tester.pumpAndSettle();
    expect(bridge.browserInputs.last, (api.PhoneBrowserAction.selectTab, '1'));
    await tester.tap(find.byTooltip('Tools, 4 open'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Close New tab').last);
    await tester.pumpAndSettle();
    expect(bridge.browserInputs.last, (api.PhoneBrowserAction.closeTab, '2'));
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('Code highlighting keeps exact text and IME composition', (
    tester,
  ) async {
    final controller = CodeController(
      path: 'pipeline.py',
      text: 'from statistics import mean\n# comment\nsamples = 12',
    );
    addTearDown(controller.dispose);
    await surface(tester, Scaffold(body: TextField(controller: controller)));
    final context = tester.element(find.byType(TextField));
    final span = controller.buildTextSpan(
      context: context,
      style: const TextStyle(),
      withComposing: true,
    );
    expect(span.toPlainText(), controller.text);
    expect(
      span.children!.whereType<TextSpan>().any(
        (span) => span.text == 'from' && span.style?.color != null,
      ),
      isTrue,
    );
    controller.value = controller.value.copyWith(
      composing: const TextRange(start: 0, end: 4),
    );
    final composing = controller.buildTextSpan(
      context: context,
      style: const TextStyle(),
      withComposing: true,
    );
    expect(composing.toPlainText(), controller.text);
    expect(
      composing.children!.whereType<TextSpan>().any(
        (span) => span.style?.decoration == TextDecoration.underline,
      ),
      isTrue,
    );
  });

  testWidgets('Branch picker confirms selection and protects unsaved files', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Editor'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Open file'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Branch / worktree'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('feature'));
    await tester.pumpAndSettle();
    expect(find.text('Switch to feature?'), findsOneWidget);
    expect(bridge.checkouts, isEmpty);
    await tester.tap(find.text('Switch'));
    await tester.pumpAndSettle();
    expect(bridge.checkouts, ['feature']);
    await tester.tap(find.byTooltip('Open file'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('main.dart'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'unsaved');
    await tester.tap(find.byTooltip('Open file'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Branch / worktree'));
    await tester.pumpAndSettle();
    expect(
      find.text(
        'Save or close changed files before switching branch or worktree.',
      ),
      findsOneWidget,
    );
    expect(find.text('unsaved'), findsOneWidget);
    expect(bridge.checkouts, ['feature']);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets(
    'Browser audio uses PCM output and stops when the tool is hidden',
    (tester) async {
      const channel = MethodChannel('bot.kanto.flutter/browser_audio');
      final calls = <MethodCall>[];
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (
        call,
      ) async {
        calls.add(call);
        return null;
      });
      addTearDown(
        () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
          channel,
          null,
        ),
      );
      final bridge = ToolsBridge();
      await workspace(tester, bridge);
      await tester.tap(find.text('Browser'));
      await tester.pumpAndSettle();
      bridge.browser.add(
        api.PhoneBrowserUpdate.view(
          view: api.PhoneBrowserView(
            session: BigInt.from(41),
            url: 'https://example.com',
            title: 'Example',
            tabs: const [],
            lease: Uint8List(16),
          ),
        ),
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('Unmute'), findsNothing);
      await tester.tap(find.byTooltip('More'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Page keyboard'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Esc'));
      await tester.pump();
      bridge.browser.add(
        const api.PhoneBrowserUpdate.audio(
          data: 'AAAAAA==',
          sampleRate: 48000,
          channels: 2,
        ),
      );
      await tester.pump();
      await tester.pump();
      expect(
        calls.map((call) => call.method),
        containsAllInOrder(['start', 'push']),
      );
      await tester.tap(find.byTooltip('Tools, 1 open'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
      await tester.tap(find.text('Editor').last);
      await tester.pump();
      expect(calls.last.method, 'stop');
      await tester.pumpWidget(const SizedBox());
      await bridge.browser.close();
    },
  );

  testWidgets('Tools has the four phone tools and a dismissible sheet', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    expect(find.text('Open a tool'), findsOneWidget);
    expect(find.text('Browser'), findsOneWidget);
    expect(find.text('Terminal'), findsOneWidget);
    expect(find.text('Editor'), findsOneWidget);
    expect(find.text('Subagents'), findsOneWidget);
    expect(find.text('Workflows'), findsNothing);
    final label = tester.element(find.text('Open a tool'));
    expect(DefaultTextStyle.of(label).style.fontFamily, 'Phone Sans');
    await tester.tap(find.text('Browser'));
    await tester.pumpAndSettle();
    bridge.browser.add(api.PhoneBrowserUpdate.view(view: bridge.browserView));
    await tester.pumpAndSettle();
    // A new tab is ready to type into.
    final address = tester.widget<TextField>(find.byType(TextField).first);
    expect(address.focusNode?.hasFocus, isTrue);
    await tester.tap(find.byTooltip('Tools, 1 open'));
    await tester.pumpAndSettle();
    expect(find.text('New tab'), findsOneWidget);
    expect(find.bySemanticsLabel('Open a new tool'), findsOneWidget);
    await tester.tapAt(const Offset(195, 20));
    await tester.pumpAndSettle();
    expect(find.text('New tab'), findsNothing);
    expect(tester.takeException(), isNull);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('A sideways swipe past a third closes a tool; More closes too', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Terminal'));
    await tester.pumpAndSettle();
    expect(find.text('Full access'), findsNothing);
    await tester.tap(find.byTooltip('Tools, 1 open'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Subagents').last);
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Tools, 2 open'));
    await tester.pumpAndSettle();
    // A short drag springs back.
    await tester.drag(find.text('Terminal').first, const Offset(-60, 0));
    await tester.pumpAndSettle();
    expect(find.byTooltip('Close Terminal'), findsOneWidget);
    await tester.drag(find.text('Terminal').first, const Offset(-200, 0));
    await tester.pumpAndSettle();
    expect(find.byTooltip('Close Terminal'), findsNothing);
    expect(find.byTooltip('Close Subagents'), findsOneWidget);
    await tester.tapAt(const Offset(195, 20));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('More'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Close Subagents'));
    await tester.pumpAndSettle();
    expect(find.text('Open a tool'), findsOneWidget);
    expect(find.byTooltip('More'), findsNothing);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('Editor retains text across switching and saves exact text', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Editor'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Open file'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('main.dart'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'changed\n日本語');
    await tester.tap(find.byTooltip('Tools, 1 open'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Subagents').last);
    await tester.pumpAndSettle();
    expect(find.text('Verify tests'), findsOneWidget);
    expect(find.text('Done'), findsOneWidget);
    await tester.tap(find.byTooltip('Tools, 2 open'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Editor').first);
    await tester.pumpAndSettle();
    expect(find.text('changed\n日本語'), findsOneWidget);
    final source = tester.widget<TextField>(find.byType(TextField));
    expect(source.style?.fontFamily, 'Phone Mono');
    expect(source.style?.fontSize, 12);
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.fileSaves, ['changed\n日本語']);
    expect(find.text('Save'), findsNothing);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('Subagents keep their rows while a read retries quietly', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Subagents'));
    await tester.pumpAndSettle();
    expect(find.text('Verify tests'), findsOneWidget);

    bridge.failWorkerRead = true;
    bridge.machineUpdates.add(
      const api.MachineUpdate.dataChanged(
        machineId: 'a',
        domain: api.PhoneChangeDomain.all,
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pump();
    expect(bridge.workerReads, 2);
    expect(find.text('Verify tests'), findsOneWidget);
    expect(find.textContaining('Private worker read detail'), findsNothing);

    bridge.failWorkerRead = false;
    bridge.phoneWorkers = [];
    await tester.pump(const Duration(seconds: 2));
    await tester.pump();
    expect(find.text('Verify tests'), findsNothing);
    expect(find.text('No subagents yet.'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets(
    'Subagent detail maps status and a rejected Stop can be retried',
    (tester) async {
      final bridge = ToolsBridge()
        ..failStop = true
        ..phoneWorkers = const [
          api.PhoneWorker(
            runId: 'child-run',
            chatId: 8,
            name: 'Sol',
            assignment: 'Verify tests',
            status: 'Working',
            active: true,
            error: 'Private worker detail',
          ),
        ];
      await workspace(tester, bridge);
      await tester.tap(find.text('Subagents'));
      await tester.pump();
      await tester.pump();
      await tester.tap(find.text('Verify tests'));
      await tester.pumpAndSettle();
      expect(find.text('Running'), findsOneWidget);
      expect(find.text('Working'), findsNothing);
      expect(find.textContaining('Private worker detail'), findsNothing);
      expect(find.widgetWithText(OutlinedButton, 'Open conversation'), findsOneWidget);

      final stop = find.widgetWithText(OutlinedButton, 'Stop');
      final toast = find.text("Couldn't stop it. Try again.");
      await tester.tap(stop);
      await tester.pumpAndSettle();
      expect(bridge.stoppedRuns, ['child-run']);
      expect(find.textContaining('Private stop detail'), findsNothing);
      expect(toast, findsOneWidget);
      expect(tester.widget<OutlinedButton>(stop).onPressed, isNotNull);

      bridge.failStop = false;
      await tester.tap(stop);
      await tester.pump();
      await tester.pump();
      expect(bridge.stoppedRuns, ['child-run', 'child-run']);
      expect(toast, findsNothing);
      await tester.pumpWidget(const SizedBox());
    },
  );

  testWidgets('Editor keeps listed files when a refresh needs a retry', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    await _openEditor(tester, bridge);
    final reads = bridge.directoryReads;
    bridge.failDirectory = true;
    await tester.tap(find.byTooltip('Open file'));
    await tester.pumpAndSettle();
    expect(bridge.directoryReads, reads + 1);
    expect(find.widgetWithText(ToolRow, 'main.dart'), findsOneWidget);
    expect(find.text('Retry'), findsNothing);
    expect(find.textContaining('Private directory'), findsNothing);
    bridge.failDirectory = false;
    bridge.fileName = 'new.dart';
    await tester.pump(const Duration(milliseconds: 500));
    await tester.pump();
    expect(find.text('new.dart'), findsOneWidget);
    expect(bridge.directoryReads, reads + 2);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('A refused file open leaves the current file selected', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    await _openEditor(tester, bridge);
    bridge.fileName = 'other.dart';
    bridge.failOpen = true;
    await tester.tap(find.byTooltip('Open file'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('other.dart'));
    await tester.pumpAndSettle();
    expect(bridge.openedFiles, ['main.dart', 'other.dart']);
    expect(find.text('original'), findsOneWidget);
    expect(find.text("Couldn't open the file. Try again."), findsOneWidget);
    expect(find.textContaining('Private file'), findsNothing);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('A refused checkout switch leaves the current file open', (
    tester,
  ) async {
    final bridge = ToolsBridge()..failCheckout = true;
    await _openEditor(tester, bridge);
    await tester.tap(find.byTooltip('Open file'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Branch / worktree'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('feature'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Switch'));
    await tester.pumpAndSettle();
    expect(bridge.checkouts, ['feature']);
    expect(find.text('original'), findsOneWidget);
    expect(find.text("Couldn't switch. Try again."), findsOneWidget);
    expect(find.textContaining('Private checkout'), findsNothing);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('Editor keeps unsaved text after a conflict', (tester) async {
    final bridge = ToolsBridge()..conflict = true;
    await workspace(tester, bridge);
    await tester.tap(find.text('Editor'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Open file'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('main.dart'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'unsaved');
    await tester.pump();
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text('unsaved'), findsOneWidget);
    expect(find.text("Couldn't save the file. Try again."), findsOneWidget);
    expect(find.textContaining('The file changed'), findsNothing);
    expect(bridge.fileSaves, isEmpty);
    await tester.pumpWidget(const SizedBox());
    await bridge.browser.close();
  });

  testWidgets('Terminal opens directly and sends real key bytes', (
    tester,
  ) async {
    final bridge = ToolsBridge();
    await workspace(tester, bridge);
    await tester.tap(find.text('Terminal'));
    await tester.pumpAndSettle();
    expect(find.text('Full access'), findsNothing);
    await tester.tap(find.text('Open Terminal'));
    await tester.pumpAndSettle();
    expect(find.byType(AlertDialog), findsNothing);
    expect(find.bySemanticsLabel('real output'), findsOneWidget);
    expect(find.byType(TerminalScreen), findsOneWidget);
    await tester.tap(find.text('Ctrl C'));
    await tester.pump();
    await tester.tap(find.bySemanticsLabel('↑'));
    await tester.pump();
    expect(bridge.inputs, ['\x03', '\x1b[A']);
    tester.view.physicalSize = const Size(390, 500);
    await tester.pump();
    await tester.pump();
    expect(bridge.sizes, isNotEmpty);
    await tester.pumpWidget(const SizedBox());
    await tester.pump();
    expect(bridge.inputs.last, 'close');
    await bridge.browser.close();
  });
}
