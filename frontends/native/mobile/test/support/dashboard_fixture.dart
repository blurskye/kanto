// Two machines as the crisp mock's phone dashboard shots show them, at 14:30
// UTC on Monday 16 Nov 2026: fifteen things waiting, four runs going, ten done,
// one stopped and one failed, and three schedules due this evening.
import 'package:kanto/src/rust/api.dart' as api;

import 'fake_bridge.dart';

final dashboardNow = DateTime.utc(2026, 11, 16, 14, 30);
final int _now = dashboardNow.millisecondsSinceEpoch ~/ 1000;

/// Unix seconds at `h:m` today, UTC.
int at(int h, int m) =>
    DateTime.utc(2026, 11, 16, h, m).millisecondsSinceEpoch ~/ 1000;

int ago(int minutes) => _now - minutes * 60;

const dashboardMachines = [
  api.MachineSummary(id: 'a', label: 'desync', isDefault: true),
  api.MachineSummary(id: 'b', label: 'Research VPS', isDefault: false),
];

api.BotInfo dashboardBot(String id, String name, String seed) => api.BotInfo(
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

api.QuestionPrompt prompt(
  String text, {
  List<String> options = const [],
  String? header,
}) => api.QuestionPrompt(
  text: text,
  header: header,
  kind: options.isEmpty ? api.PromptKind.text : api.PromptKind.choice,
  options: options,
  multiSelect: false,
  allowOther: true,
);

api.RunHistoryRow run(
  String id,
  String title,
  api.RunHistoryKind kind,
  int start,
  int? end, {
  int chat = 1,
  api.RunHistoryState? state,
  String? bot,
  String? agent,
  String? project,
  String? step,
  String? report,
  int workers = 0,
}) => api.RunHistoryRow(
  runId: id,
  chatId: chat,
  kind: kind,
  title: title,
  agentId: agent,
  model: agent == null ? null : 'gpt-6.1',
  projectId: project,
  botId: bot,
  origin: const api.RunHistoryOrigin.session(),
  createdAt: start,
  settledAt: end,
  state:
      state ??
      (end == null
          ? api.RunHistoryState.running
          : api.RunHistoryState.completed),
  workerCount: workers,
  step: step,
  report: report,
);

const _logo =
    '<svg viewBox="0 0 24 24" xmlns="http://www.w3.org/2000/svg">'
    '<circle cx="12" cy="12" r="7" fill="none" stroke="currentColor" stroke-width="2"/></svg>';

const _openai = api.AttentionAccount(
  accountId: 'openai-work',
  provider: 'OpenAI',
  label: 'Work',
  logoSvg: _logo,
);

const _anthropic = api.AttentionAccount(
  accountId: 'claude',
  provider: 'Anthropic',
  label: 'Personal',
);

/// The dashboard's bridge: each machine its own feed, runs and names.
class DashboardBridge extends FakeBridge {
  DashboardBridge() {
    bots = [
      dashboardBot('kanto', 'Kanto', 'kanto'),
      dashboardBot('research', 'Research companion', 'research-companion'),
    ];
    agentChoices = const [
      api.AgentChoice(
        id: 'sisyphus',
        name: 'Sisyphus',
        isMainAgent: true,
        isSubagent: false,
        defaultEffort: 'high',
        defaultEffortLabel: 'High',
      ),
    ];
  }

  final Map<String, api.AttentionFeed> feeds = {
    'a': api.AttentionFeed(
      rows: [
        api.AttentionRow(
          eventId: 'question:digest',
          kind: api.AttentionKind.question(
            questionId: 'digest',
            prompts: [prompt('Which repos should the weekly digest cover?')],
          ),
          botId: 'kanto',
          chatId: 3,
          since: ago(17),
          seen: false,
        ),
        api.AttentionRow(
          eventId: 'bot-ask:push',
          kind: api.AttentionKind.botAsk(
            askId: 'push',
            runId: 'run-push',
            botName: 'Kanto',
            action: 'run a command',
            command: 'git push origin harness/compaction',
            scope: 'commands',
          ),
          botId: 'kanto',
          projectId: 'dir-kanto',
          chatId: 4,
          since: ago(4),
          seen: false,
        ),
        api.AttentionRow(
          eventId: 'bot-ask:cache',
          kind: api.AttentionKind.botAsk(
            askId: 'cache',
            runId: 'run-cache',
            botName: 'Research companion',
            action: 'push to Research lab',
            command:
                'git push origin sources-refresh && git status --short --branch',
            scope: 'project:dir-research',
          ),
          botId: 'research',
          projectId: 'dir-research',
          chatId: 8,
          since: ago(2),
          seen: false,
        ),
        api.AttentionRow(
          eventId: 'connector:telegram',
          kind: const api.AttentionKind.connectorDown(
            connectionId: 'telegram',
            service: 'Telegram',
            status: 'Reconnect required',
            explanation: 'The bot token was revoked.',
          ),
          botId: 'kanto',
          since: ago(40),
          seen: false,
        ),
        api.AttentionRow(
          eventId: 'schedule-blocked:backup',
          kind: const api.AttentionKind.scheduleBlocked(
            scheduleId: 'backup',
            title: 'Nightly backup',
            reason: 'The backup folder is gone.',
          ),
          since: ago(90),
          seen: false,
        ),
        api.AttentionRow(
          eventId: 'result:inbox',
          kind: const api.AttentionKind.scheduleResult(
            occurrenceId: 'inbox-16',
            title: 'Inbox sweep',
            messageId: 41,
          ),
          botId: 'kanto',
          chatId: 3,
          since: ago(60),
          seen: false,
        ),
        api.AttentionRow(
          eventId: 'secret:github',
          kind: api.AttentionKind.secretExpiring(
            name: 'GITHUB_TOKEN',
            expiresAt: _now + 3 * 86400,
            state: api.SecretCondition.configured,
          ),
          since: ago(300),
          seen: false,
        ),
        api.AttentionRow(
          eventId: 'sign-in:claude',
          kind: const api.AttentionKind.accountSignIn(account: _anthropic),
          since: ago(200),
          seen: false,
        ),
        api.AttentionRow(
          eventId: 'quota:openai-work',
          kind: api.AttentionKind.quotaLow(
            account: _openai,
            window: 'Weekly',
            usedPercent: 91.4,
            resetsAt: at(23, 0),
          ),
          since: ago(30),
          seen: false,
        ),
        api.AttentionRow(
          eventId: 'reset:openai-work',
          kind: api.AttentionKind.resetExpiring(
            account: _openai,
            benefitId: 'reset-1',
            expiresAt: _now + 2 * 86400,
          ),
          since: ago(20),
          seen: false,
        ),
      ],
      count: 10,
    ),
    'b': api.AttentionFeed(
      rows: [
        api.AttentionRow(
          eventId: 'question:split',
          kind: api.AttentionKind.question(
            questionId: 'split',
            prompts: [
              prompt(
                '2025 or 2026 split for the holdout set?',
                options: ['2025', '2026'],
              ),
            ],
          ),
          projectId: 'dir-research',
          chatId: 5,
          since: ago(9),
          seen: false,
        ),
        api.AttentionRow(
          eventId: 'question:rows',
          kind: api.AttentionKind.question(
            questionId: 'rows',
            prompts: [prompt('Keep the 2024 rows in the baseline?')],
          ),
          projectId: 'dir-research',
          chatId: 7,
          since: ago(1),
          seen: false,
        ),
        api.AttentionRow(
          eventId: 'run-failed:fetch',
          kind: api.AttentionKind.failedRun(
            runId: 'b-fetch',
            title: 'Paper fetch',
            message: 'arXiv answered 503 three times.',
            settledAt: at(13, 37),
          ),
          projectId: 'dir-research',
          chatId: 9,
          since: at(13, 37),
          seen: false,
        ),
        api.AttentionRow(
          eventId: 'quota:openai-vps',
          kind: api.AttentionKind.quotaLow(
            account: _openai,
            window: '5 hour',
            usedPercent: 84,
            resetsAt: at(17, 0),
          ),
          since: ago(25),
          seen: false,
        ),
      ],
      count: 4,
    ),
  };

  final Map<String, List<api.BotChangeInfo>> changes = {
    'a': [
      api.BotChangeInfo(
        botId: 'kanto',
        projectId: 'dir-kanto',
        path: '/copies/kanto',
        worktree: true,
        branch: 'bot/kanto/settings',
        files: 3,
        added: 48,
        removed: 12,
        paths: const [],
        chatId: 3,
        updatedAt: ago(15),
      ),
    ],
  };

  final Map<String, List<api.ProjectGroup>> chats = {
    'a': const [
      api.ProjectGroup(
        projectId: 1,
        title: 'Kanto',
        chats: [
          api.ChatSummary(id: 3, title: 'Kanto', botIds: ['kanto']),
          api.ChatSummary(
            id: 4,
            title: 'Compaction follow-up',
            runningRunId: 'a-compaction',
            botIds: [],
          ),
          api.ChatSummary(
            id: 6,
            title: 'Weekly sync',
            botIds: ['kanto', 'research'],
          ),
        ],
      ),
    ],
    'b': const [
      api.ProjectGroup(
        projectId: 2,
        title: 'Research lab',
        chats: [
          api.ChatSummary(
            id: 5,
            title: 'Holdout baseline',
            runningRunId: 'b-baseline',
            botIds: [],
          ),
          api.ChatSummary(id: 7, title: 'Baseline rows', botIds: []),
        ],
      ),
    ],
  };

  final Map<String, List<api.RunHistoryRow>> machineRuns = {
    'a': [
      run(
        'a-settings',
        'Refactor settings rows',
        api.RunHistoryKind.chat,
        at(10, 15),
        at(10, 50),
        chat: 4,
        agent: 'sisyphus',
        project: 'dir-kanto',
        report: 'Rows now share one widget.',
      ),
      run(
        'a-digest',
        'Morning digest',
        api.RunHistoryKind.bot,
        at(11, 20),
        at(11, 27),
        chat: 3,
        bot: 'kanto',
        report: 'Sent 6 links.',
      ),
      run(
        'a-compact',
        'Compaction pass',
        api.RunHistoryKind.chat,
        at(12, 0),
        at(12, 54),
        chat: 4,
        agent: 'sisyphus',
        project: 'dir-kanto',
        state: api.RunHistoryState.cancelled,
      ),
      run(
        'a-notes',
        'Release notes',
        api.RunHistoryKind.subagent,
        at(12, 35),
        at(12, 41),
        chat: 4,
        agent: 'sisyphus',
        project: 'dir-kanto',
        report: 'Drafted 9 lines.',
      ),
      run(
        'a-inbox',
        'Inbox sweep',
        api.RunHistoryKind.bot,
        at(13, 20),
        at(13, 27),
        chat: 3,
        bot: 'kanto',
        report: 'Archived 14 threads.',
      ),
      run(
        'a-lint',
        'Lint the workspace',
        api.RunHistoryKind.chat,
        at(9, 10),
        at(9, 40),
        chat: 4,
        agent: 'sisyphus',
        project: 'dir-kanto',
        report: 'Lint is clean.',
      ),
      run(
        'a-eval',
        'Nightly eval',
        api.RunHistoryKind.workflow,
        at(14, 5),
        null,
        chat: 6,
        project: 'dir-kanto',
        step: 'Scoring batch 3 of 5',
        workers: 2,
      ),
      run(
        'a-compaction',
        'Compaction follow-up',
        api.RunHistoryKind.chat,
        at(14, 16),
        null,
        chat: 4,
        agent: 'sisyphus',
        project: 'dir-kanto',
        step: 'Checking the summary',
      ),
      run(
        'a-sweep',
        'Issue triage',
        api.RunHistoryKind.bot,
        at(14, 26),
        null,
        chat: 3,
        bot: 'kanto',
        step: 'Reading new issues',
      ),
    ],
    'b': [
      run(
        'b-arxiv',
        'Fetch new papers',
        api.RunHistoryKind.chat,
        at(8, 0),
        at(8, 30),
        chat: 5,
        agent: 'sisyphus',
        project: 'dir-research',
        report: '12 new papers.',
      ),
      run(
        'b-cache',
        'Clean the cache',
        api.RunHistoryKind.subagent,
        at(9, 0),
        at(9, 20),
        chat: 5,
        agent: 'sisyphus',
        project: 'dir-research',
        report: 'Freed 4 GB.',
      ),
      run(
        'b-profile',
        'Profile the loader',
        api.RunHistoryKind.chat,
        at(10, 40),
        at(11, 55),
        chat: 5,
        agent: 'sisyphus',
        project: 'dir-research',
        report: 'Parsing takes 70% of load time.',
      ),
      run(
        'b-split',
        'Holdout split',
        api.RunHistoryKind.subagent,
        at(11, 5),
        at(11, 35),
        chat: 5,
        agent: 'sisyphus',
        project: 'dir-research',
        report: 'Split saved.',
      ),
      run(
        'b-sweep',
        'Eval sweep',
        api.RunHistoryKind.subagent,
        at(12, 30),
        at(13, 18),
        chat: 5,
        agent: 'sisyphus',
        project: 'dir-research',
        report: 'Best run: lr 3e-4.',
      ),
      run(
        'b-fetch',
        'Paper fetch',
        api.RunHistoryKind.workflow,
        at(13, 25),
        at(13, 37),
        chat: 9,
        project: 'dir-research',
        state: api.RunHistoryState.failed,
      ),
      run(
        'b-baseline',
        'Rerun the baseline',
        api.RunHistoryKind.chat,
        at(13, 52),
        null,
        chat: 5,
        agent: 'sisyphus',
        project: 'dir-research',
        step: 'Training epoch 4',
      ),
    ],
  };

  final Map<String, List<api.ScheduleRow>> schedules = {
    'a': [
      api.ScheduleRow(
        id: 'evening',
        revision: 1,
        name: 'Evening paper digest',
        paused: false,
        nextAt: at(16, 30),
        botId: 'research',
      ),
      api.ScheduleRow(
        id: 'reading',
        revision: 1,
        name: 'Weekly reading pass',
        paused: false,
        nextAt: at(17, 0),
        botId: 'kanto',
      ),
      api.ScheduleRow(
        id: 'backup',
        revision: 1,
        name: 'Nightly backup',
        paused: false,
        nextAt: at(23, 0),
      ),
      api.ScheduleRow(
        id: 'paused',
        revision: 1,
        name: 'Paused job',
        paused: true,
        nextAt: at(15, 0),
      ),
    ],
  };

  final List<String> watched = [];

  @override
  Future<api.AttentionFeed> attentionList(String machineId) async {
    if (refuseList.contains(machineId)) throw 'Machine is offline';
    return feeds[machineId] ?? const api.AttentionFeed(rows: [], count: 0);
  }

  /// Machines whose list cannot be read.
  final Set<String> refuseList = {};

  @override
  Future<List<api.BotChangeInfo>> listBotChanges(String machineId) async =>
      changes[machineId] ?? const [];

  @override
  Future<List<api.ProjectGroup>> listChats(String machineId) async =>
      chats[machineId] ?? const [];

  @override
  Future<List<api.ProjectName>> projectNames(String machineId) async => const [
    api.ProjectName(id: 'dir-kanto', name: 'Kanto'),
    api.ProjectName(id: 'dir-research', name: 'Research lab'),
  ];

  @override
  Future<List<api.ScheduleRow>> schedulesList(String machineId) async =>
      schedules[machineId] ?? const [];

  @override
  Stream<api.MachineUpdate> watchMachine(String machineId) {
    watched.add(machineId);
    return super.watchMachine(machineId);
  }

  @override
  Future<api.RunHistoryPage> runsList(
    String machineId, {
    required int from,
    required int to,
    int? before,
    required int limit,
  }) async {
    runQueries.add((from: from, to: to, before: before));
    final rows = (machineRuns[machineId] ?? const <api.RunHistoryRow>[]).where((
      run,
    ) {
      final end = run.settledAt ?? to;
      return run.createdAt < to && end >= from;
    }).toList();
    return api.RunHistoryPage(runs: rows);
  }
}
