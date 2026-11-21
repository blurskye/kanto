// The same cases as the web's needs.rs and today.rs tests.
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/dashboard/needs.dart';
import 'package:kanto/src/rust/api.dart' as api;

api.QuestionPrompt _prompt(
  String text,
  List<String> options, {
  String? header,
}) => api.QuestionPrompt(
  text: text,
  header: header,
  kind: options.isEmpty ? api.PromptKind.text : api.PromptKind.choice,
  options: options,
  multiSelect: false,
  allowOther: true,
);

api.AttentionRow _row(String id, api.AttentionKind kind, int since) =>
    api.AttentionRow(
      eventId: id,
      kind: kind,
      projectId: 'dir-1',
      chatId: 4,
      since: since,
      seen: false,
    );

Names _names({Map<int, List<String>> groups = const {}}) => Names(
  projects: const {'dir-1': 'Kanto'},
  agents: const {4: 'Sisyphus'},
  bots: const {'kanto': 'Kanto'},
  groups: groups,
  now: 10000,
);

const _failed = api.AttentionKind.failedRun(
  runId: 'r',
  title: 'Docs link check',
  message: 'Three links return 404.\nmore',
  settledAt: 50,
);

api.BotChangeInfo _change({
  required String bot,
  required String project,
  required bool worktree,
  String? branch,
  required int files,
  int? chat,
}) => api.BotChangeInfo(
  botId: bot,
  projectId: project,
  path: '/copy',
  worktree: worktree,
  branch: branch,
  files: files,
  added: 18,
  removed: 7,
  paths: const [],
  chatId: chat,
  updatedAt: 10,
);

api.RunHistoryRow _run(
  String id,
  api.RunHistoryState state,
  int start,
  int? end, {
  String? parent,
  String? project = '7',
  String? bot,
}) => api.RunHistoryRow(
  runId: id,
  chatId: 1,
  parentRunId: parent,
  kind: api.RunHistoryKind.chat,
  title: id,
  projectId: project,
  botId: bot,
  origin: const api.RunHistoryOrigin.session(),
  createdAt: start,
  settledAt: end,
  state: state,
  workerCount: 0,
  report: 'Lint is clean.',
);

void main() {
  test('rows sort by band, then the longest wait', () {
    final feed = api.AttentionFeed(
      rows: [
        _row('run-failed:r', _failed, 50),
        _row(
          'question:q2',
          api.AttentionKind.question(
            questionId: 'q2',
            prompts: [_prompt('Which repos?', [])],
          ),
          90,
        ),
        _row(
          'bot-ask:q1',
          api.AttentionKind.botAsk(
            askId: 'q1',
            runId: 'r',
            botName: 'Sisyphus',
            action: 'run a command',
            command: 'git push origin harness/compaction',
            scope: 'commands',
          ),
          80,
        ),
      ],
      count: 3,
    );
    final change = _change(
      bot: 'kanto',
      project: 'dir-1',
      worktree: true,
      branch: 'bot/kanto/fix',
      files: 1,
      chat: 9,
    );
    final rows = needs('m1', feed, [change], _names());
    expect(rows.map((row) => row.id), [
      'bot-ask:q1',
      'question:q2',
      'run-failed:r',
      'changes:kanto:dir-1',
    ]);
    expect(rows[0].headline, 'Sisyphus wants to run a command');
    expect(rows[0].detail, 'git push origin harness/compaction');
    expect(rows[0].meta, 'Kanto');
    final ask = rows[0].act as BotAskAct;
    expect((ask.askId, ask.bot, ask.action, ask.command),
        ('q1', 'Sisyphus', 'run a command', 'git push origin harness/compaction'));
    expect(rows[1].act, isA<AnswerAct>());
    expect(rows[2].detail, 'Run failed');
    expect(rows[2].errorGlyph, isFalse, reason: 'a failed run shows its icon');
    expect(rows[3].headline, 'Kanto');
    expect(rows[3].detail, '1 file on bot/kanto/fix');
    expect(rows[3].diff, (18, 7));
    expect((rows[3].act as ChangesAct).merge, isTrue);
    expect(rows.every((row) => row.machineId == 'm1'), isTrue);
  });

  test('plain copies never merge and seen results leave', () {
    final seen = api.AttentionRow(
      eventId: 'run-failed:r',
      kind: _failed,
      since: 1,
      seen: true,
    );
    final rows = needs('m1', api.AttentionFeed(rows: [seen], count: 1), [
      _change(bot: 'b', project: 'p', worktree: false, files: 6),
    ], const Names(now: 0));
    expect(rows, hasLength(1));
    expect(rows[0].detail, '6 files in its copy');
    expect((rows[0].act as ChangesAct).merge, isFalse);
  });

  test('one-choice questions get options; groups show their bots', () {
    final feed = api.AttentionFeed(
      rows: [
        api.AttentionRow(
          eventId: 'question:q3',
          kind: api.AttentionKind.question(
            questionId: 'q3',
            prompts: [
              _prompt('2025 or 2026 split?', ['2025', '2026']),
            ],
          ),
          projectId: 'dir-1',
          chatId: 5,
          since: 5,
          seen: false,
        ),
      ],
      count: 1,
    );
    final rows = needs('m1', feed, [], _names());
    final choice = rows[0].act as ChoiceAct;
    expect(choice.questionId, 'q3');
    expect(choice.options, ['2025', '2026']);
    expect(choice.other, isTrue);
    expect(rows[0].headline, 'Agent', reason: 'no bot, agent or chat known');
    final group = _names(
      groups: {
        5: ['a', 'b'],
      },
    );
    expect(
      needs('m1', feed, [], group)[0].actor,
      const GroupActor(['a', 'b']),
      reason: 'a group chat shows its bots together',
    );
  });

  test('upkeep rows name the account and the connector its service', () {
    const account = api.AttentionAccount(
      accountId: 'acc',
      provider: 'OpenAI',
      label: 'Work',
      logoSvg: '<svg/>',
    );
    final rows = needs(
      'm1',
      const api.AttentionFeed(
        rows: [
          api.AttentionRow(
            eventId: 'quota:acc',
            kind: api.AttentionKind.quotaLow(
              account: account,
              window: 'Weekly',
              usedPercent: 91.4,
              resetsAt: 14 * 3600 + 30 * 60,
            ),
            since: 1,
            seen: false,
          ),
          api.AttentionRow(
            eventId: 'connector:c1',
            kind: api.AttentionKind.connectorDown(
              connectionId: 'c1',
              service: 'Telegram',
              status: 'Reconnect required',
              explanation: 'Token revoked',
            ),
            botId: 'kanto',
            since: 2,
            seen: false,
          ),
        ],
        count: 2,
      ),
      [],
      _names(),
    );
    expect(rows[0].headline, 'Kanto · Telegram');
    expect(rows[0].errorGlyph, isTrue);
    expect(rows[1].headline, 'OpenAI · Work');
    expect(rows[1].detail, 'Weekly 91% used. Resets Thu 14:30.');
    expect(rows[1].actor, isA<ProviderActor>());
    expect(rows[1].showsAge, isFalse);
  });

  test('broken rows keep their actions without private reasons', () {
    final rows = needs(
      'm1',
      api.AttentionFeed(
        rows: [
          _row('run-failed:r', _failed, 1),
          _row(
            'connector:c1',
            const api.AttentionKind.connectorDown(
              connectionId: 'c1',
              service: 'Telegram',
              status: 'Reconnect required',
              explanation: 'Private connector detail',
            ),
            2,
          ),
          _row(
            'schedule-blocked:s1',
            const api.AttentionKind.scheduleBlocked(
              scheduleId: 's1',
              title: 'Backup',
              reason: 'Private schedule detail',
            ),
            3,
          ),
        ],
        count: 3,
      ),
      [],
      _names(),
    );
    expect(rows.map((row) => row.id), [
      'run-failed:r',
      'connector:c1',
      'schedule-blocked:s1',
    ]);
    expect(rows.map((row) => row.detail), [
      'Run failed',
      'Needs sign-in',
      'Blocked',
    ]);
    expect(rows[0].chatId, 4);
    expect((rows[0].act as FailedAct).eventId, 'run-failed:r');
    expect((rows[1].act as ConnectorAct).connectionId, 'c1');
    expect((rows[2].act as BlockedAct).scheduleId, 's1');
  });

  test('the fold hides only more than one row', () {
    expect(folds(5), isFalse);
    expect(folds(6), isTrue);
  });

  test('times read plainly', () {
    const day = 86400;
    expect(age(100, 100), 'now');
    expect(age(100, 340), '4 min');
    expect(age(0, 3 * 3600), '3 h');
    expect(age(0, 3 * day), '3 d');
    expect(duration(4), '4s');
    expect(duration(38 * 60 + 5), '38m 05s');
    expect(duration(54 * 60), '54m 00s');
    expect(duration(3720), '1h 02m');
    expect(clock(14 * 3600 + 30 * 60, 0), '14:30');
    expect(clock(0, 330), '05:30');
    expect(dayStart(day + 5, 0), day);
    expect(dayStart(day + 5, 120), day - 7200);
    expect(weekday(0, 0), 'Thu');
    expect(whenDay(day + 10, 10, 0), 'tomorrow');
    expect(
      secretState(3 * day + 5, api.SecretCondition.configured, 0),
      'Expires in 3 days',
    );
    expect(secretState(5, api.SecretCondition.configured, 10), 'Expired');
  });

  test('today splits running, done, stopped and failed', () {
    const day = 86400;
    final runs = [
      _run('a', api.RunHistoryState.running, day + 100, null),
      _run('b', api.RunHistoryState.queued, day - 50, null),
      _run('worker', api.RunHistoryState.running, day + 5, null, parent: 'a'),
      _run('done', api.RunHistoryState.completed, day + 1, day + 300),
      _run('stop', api.RunHistoryState.cancelled, day, day + 54 * 60),
      _run('fail', api.RunHistoryState.failed, day, day + 60),
      _run('yesterday', api.RunHistoryState.completed, 0, day - 1),
      _run(
        'bot',
        api.RunHistoryState.completed,
        day + 10,
        day + 20,
        project: null,
        bot: 'kanto',
      ),
    ];
    api.RunHistoryRow of(api.RunHistoryRow run) => run;
    expect(
      running(runs, of).map((run) => run.runId),
      ['b', 'a'],
      reason: 'workers fold under their run',
    );
    final done = finished(runs, day, of);
    expect(done.map((run) => run.runId), ['stop', 'done', 'bot']);
    expect(failed(runs, day, of), 1);
    expect(report(done[0]), 'Stopped after 54m 00s');
    expect(report(done[1]), 'Lint is clean.');
    final grouped = groups(
      done,
      of,
      (run) => run.projectId == '7' ? 'Kanto' : null,
      (id) => 'bot $id',
    );
    expect(grouped[0].name, 'Kanto');
    expect(groupCounts(grouped[0]), '1 done · 1 stopped');
    expect(grouped[1].name, 'bot kanto');
    expect(summary(2, 2, 1, 1), '2 running · 2 done · 1 stopped · 1 failed');
    expect(summary(0, 3, 0, 0), '3 done');
  });

  test("a running run's meta names agent, time and workers", () {
    final live = _run('a', api.RunHistoryState.running, 0, null);
    final two = api.RunHistoryRow(
      runId: live.runId,
      chatId: live.chatId,
      kind: live.kind,
      title: live.title,
      origin: live.origin,
      createdAt: 0,
      state: live.state,
      workerCount: 2,
    );
    expect(
      runMeta(two, 'Sisyphus', 38 * 60 + 5),
      'Sisyphus · 38m 05s · +2 workers',
    );
    final flow = api.RunHistoryRow(
      runId: 'w',
      chatId: 1,
      kind: api.RunHistoryKind.workflow,
      title: 'w',
      origin: const api.RunHistoryOrigin.session(),
      createdAt: 0,
      state: api.RunHistoryState.running,
      workerCount: 1,
    );
    expect(runMeta(flow, '', 4), 'Workflow · 4s · +1 worker');
  });
}
