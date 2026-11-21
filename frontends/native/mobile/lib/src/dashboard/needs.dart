// The attention list turned into rows a person reads: which band a row sits
// in, who it is about, a headline, the thing itself and what settles it. Plus
// the day's runs: what runs now, what settled, and the plain words for both.
// The same rules and words as the web's `features/attention/needs.rs` and
// `features/workspace/dashboard/today.rs`.
import '../rust/api.dart' as api;
import 'timeline.dart' show runActive;

/// Bands in list order. Inside a band the row that has waited longest is on top.
enum Band { waiting, broken, results, changes, upkeep }

/// Who a row is about: a bot (its face), a group chat (its bots' faces), an
/// agent run (its name is in the row, so nothing is drawn), or an icon.
sealed class Actor {
  const Actor();
}

class BotActor extends Actor {
  const BotActor(this.id);
  final String id;
  @override
  bool operator ==(Object other) => other is BotActor && other.id == id;
  @override
  int get hashCode => id.hashCode;
}

class GroupActor extends Actor {
  const GroupActor(this.ids);
  final List<String> ids;
  @override
  bool operator ==(Object other) =>
      other is GroupActor && other.ids.join('\n') == ids.join('\n');
  @override
  int get hashCode => ids.join('\n').hashCode;
}

class AgentActor extends Actor {
  const AgentActor();
}

class ErrorActor extends Actor {
  const ErrorActor();
}

class KeyActor extends Actor {
  const KeyActor();
}

/// A provider's mark, as the adapter ships it.
class ProviderActor extends Actor {
  const ProviderActor(this.svg);
  final String svg;
}

/// What settles the row, with what the call needs.
sealed class Act {
  const Act();
}

/// Allow or Deny one bot request.
class BotAskAct extends Act {
  const BotAskAct(this.askId, this.bot, this.action, this.command);
  final String askId;
  final String bot;
  final String action;
  final String? command;
}

/// A question with one pick: an option each, and Other… when typing is allowed.
class ChoiceAct extends Act {
  const ChoiceAct(this.questionId, this.options, {required this.other});
  final String questionId;
  final List<String> options;
  final bool other;
}

/// Any other question is answered in its chat.
class AnswerAct extends Act {
  const AnswerAct();
}

class FailedAct extends Act {
  const FailedAct(this.eventId);
  final String eventId;
}

class ConnectorAct extends Act {
  const ConnectorAct(this.connectionId);
  final String connectionId;
}

class BlockedAct extends Act {
  const BlockedAct(this.scheduleId);
  final String scheduleId;
}

class ResultAct extends Act {
  const ResultAct(this.eventId);
  final String eventId;
}

class ChangesAct extends Act {
  const ChangesAct(this.botId, this.projectId, {required this.merge});
  final String botId;
  final String projectId;

  /// Only a worktree copy merges; a plain copy is reviewed or discarded.
  final bool merge;
}

class SecretAct extends Act {
  const SecretAct();
}

class SignInAct extends Act {
  const SignInAct();
}

class QuotaAct extends Act {
  const QuotaAct();
}

class ResetAct extends Act {
  const ResetAct(this.eventId);
  final String eventId;
}

class Need {
  const Need({
    required this.id,
    required this.machineId,
    required this.band,
    required this.actor,
    this.botId,
    required this.headline,
    this.meta = '',
    required this.detail,
    this.diff,
    required this.since,
    this.chatId,
    required this.act,
  });
  final String id;
  final String machineId;
  final Band band;
  final Actor actor;
  final String? botId;
  final String headline;

  /// Where: the project. Bot requests show it on its own line.
  final String meta;

  /// The thing itself, one line.
  final String detail;

  /// Lines added and removed in a bot copy.
  final (int, int)? diff;
  final int since;
  final int? chatId;
  final Act act;

  /// Upkeep rows state a fact rather than a wait, so they carry no age.
  bool get showsAge => band != Band.upkeep;

  /// The face looks up at you, except on upkeep rows.
  bool get attention => band != Band.upkeep;

  /// Broken rows carry the error glyph before their reason, except a failed run.
  bool get errorGlyph => band == Band.broken && act is! FailedAct;
}

/// Names the rows refer to by id, gathered from what the dashboard loaded.
class Names {
  const Names({
    this.bots = const {},
    this.projects = const {},
    this.agents = const {},
    this.chats = const {},
    this.groups = const {},
    required this.now,
    this.offsetMinutes = 0,
  });
  final Map<String, String> bots;

  /// Project names by directory id and by saved project id.
  final Map<String, String> projects;

  /// The agent running in each chat, by chat id.
  final Map<int, String> agents;
  final Map<int, String> chats;

  /// The bots in each group chat (more than one bot), by chat id.
  final Map<int, List<String>> groups;

  /// Unix seconds.
  final int now;
  final int offsetMinutes;

  String project(String? id) => id == null ? '' : projects[id] ?? '';
  String? bot(String? id) => id == null ? null : bots[id] ?? id;
}

/// Every row in list order: bands first, then the longest wait.
List<Need> needs(
  String machineId,
  api.AttentionFeed feed,
  List<api.BotChangeInfo> changes,
  Names names,
) {
  final rows = [
    for (final row in feed.rows)
      // Actions need the detailed copy list, which also works on older runtimes.
      if (row.kind is! api.AttentionKind_Changes &&
          !(row.seen && informational(row.kind)))
        _need(machineId, row, names),
    for (final change in changes) _copy(machineId, change, names),
  ];
  rows.sort(compareNeeds);
  return rows;
}

/// Band, then the longest wait, then the id.
int compareNeeds(Need a, Need b) {
  final band = a.band.index.compareTo(b.band.index);
  if (band != 0) return band;
  final since = a.since.compareTo(b.since);
  if (since != 0) return since;
  return a.id.compareTo(b.id);
}

/// Rows that report rather than wait leave once seen on any device.
bool informational(api.AttentionKind kind) =>
    kind is api.AttentionKind_FailedRun ||
    kind is api.AttentionKind_ScheduleResult ||
    kind is api.AttentionKind_ResetExpiring;

/// Rows shown before the rest fold behind "n more".
const fold = 4;

/// The list folds only when that hides more than one row.
bool folds(int len) => len > fold + 1;

Need _need(String machineId, api.AttentionRow row, Names names) {
  final bot = names.bot(row.botId);
  final group = row.chatId == null ? null : names.groups[row.chatId];
  Actor face(Actor fallback) => group != null
      ? GroupActor(group)
      : row.botId != null
      ? BotActor(row.botId!)
      : fallback;
  String who() =>
      bot ??
      (row.chatId == null ? null : names.agents[row.chatId]) ??
      (row.chatId == null ? null : names.chats[row.chatId]) ??
      'Agent';
  Actor accountFace(api.AttentionAccount account) => account.logoSvg == null
      ? const KeyActor()
      : ProviderActor(account.logoSvg!);
  final (band, actor, headline, detail, act) = switch (row.kind) {
    api.AttentionKind_BotAsk(
      :final askId,
      :final botName,
      :final action,
      :final command,
    ) =>
      (
        Band.waiting,
        face(const AgentActor()),
        '$botName wants to $action',
        command ?? '',
        BotAskAct(askId, botName, action, command),
      ),
    api.AttentionKind_Question(:final questionId, :final prompts) => (
      Band.waiting,
      face(const AgentActor()),
      who(),
      prompts.map((p) => p.text).join(' · '),
      _choice(questionId, prompts) ?? const AnswerAct(),
    ),
    api.AttentionKind_FailedRun(:final title) => (
      Band.broken,
      face(const ErrorActor()),
      title,
      'Run failed',
      FailedAct(row.eventId),
    ),
    api.AttentionKind_Changes() =>
      throw StateError('Copy actions use the detailed change list'),
    api.AttentionKind_ConnectorDown(:final connectionId, :final service) => (
      Band.broken,
      face(const ErrorActor()),
      [?bot, if (service.isNotEmpty) service].join(' · '),
      'Needs sign-in',
      ConnectorAct(connectionId),
    ),
    api.AttentionKind_ScheduleBlocked(:final scheduleId, :final title) => (
      Band.broken,
      face(const ErrorActor()),
      title,
      'Blocked',
      BlockedAct(scheduleId),
    ),
    api.AttentionKind_ScheduleResult(:final title) => (
      Band.results,
      face(const AgentActor()),
      title,
      'Finished and left a report.',
      ResultAct(row.eventId),
    ),
    api.AttentionKind_SecretExpiring(
      :final name,
      :final expiresAt,
      :final state,
    ) =>
      (
        Band.upkeep,
        const KeyActor(),
        name,
        secretState(expiresAt, state, names.now),
        const SecretAct(),
      ),
    api.AttentionKind_AccountSignIn(:final account) => (
      Band.upkeep,
      accountFace(account),
      _join(account.provider, account.label),
      'Needs sign-in. Runs on it fail.',
      const SignInAct(),
    ),
    api.AttentionKind_QuotaLow(
      :final account,
      :final window,
      :final usedPercent,
      :final resetsAt,
    ) =>
      (
        Band.upkeep,
        accountFace(account),
        _join(account.provider, account.label),
        '$window ${usedPercent.toStringAsFixed(0)}% used.'
            '${resetsAt == null ? '' : ' Resets ${weekday(resetsAt, names.offsetMinutes)} ${clock(resetsAt, names.offsetMinutes)}.'}',
        const QuotaAct(),
      ),
    api.AttentionKind_ResetExpiring(:final account, :final expiresAt) => (
      Band.upkeep,
      accountFace(account),
      _join(account.provider, account.label),
      'A reset expires ${whenDay(expiresAt, names.now, names.offsetMinutes)}, unused.',
      ResetAct(row.eventId),
    ),
  };
  return Need(
    id: row.eventId,
    machineId: machineId,
    band: band,
    actor: actor,
    botId: row.botId,
    headline: headline,
    meta: names.project(row.projectId),
    detail: detail,
    since: row.since,
    chatId: row.chatId,
    act: act,
  );
}

/// A bot set to copy that finished in its own copy, not merged yet.
Need _copy(String machineId, api.BotChangeInfo change, Names names) {
  final files = '${change.files} file${change.files == 1 ? '' : 's'}';
  final group = change.chatId == null ? null : names.groups[change.chatId];
  return Need(
    id: 'changes:${change.botId}:${change.projectId}',
    machineId: machineId,
    band: Band.changes,
    actor: group != null ? GroupActor(group) : BotActor(change.botId),
    botId: change.botId,
    headline: names.bot(change.botId)!,
    meta: names.project(change.projectId),
    detail: change.branch != null
        ? '$files on ${change.branch}'
        : '$files in its copy',
    diff: (change.added, change.removed),
    since: change.updatedAt,
    chatId: change.chatId,
    act: ChangesAct(
      change.botId,
      change.projectId,
      merge: change.worktree && change.branch != null,
    ),
  );
}

/// One question with one pick from its options.
ChoiceAct? _choice(String questionId, List<api.QuestionPrompt> prompts) {
  if (prompts.length != 1) return null;
  final only = prompts.single;
  if (only.kind != api.PromptKind.choice ||
      only.multiSelect ||
      only.options.isEmpty) {
    return null;
  }
  return ChoiceAct(questionId, only.options, other: only.allowOther);
}

String _join(String provider, String account) =>
    [provider, account].where((part) => part.isNotEmpty).join(' · ');

const _day = 86400;

String secretState(int? expiresAt, api.SecretCondition state, int now) {
  if (state == api.SecretCondition.revoked) return 'Revoked';
  if (state == api.SecretCondition.unavailable) return 'Unavailable';
  if (expiresAt == null) {
    return state == api.SecretCondition.expired ? 'Expired' : 'Expires soon';
  }
  if (expiresAt <= now) return 'Expired';
  return switch ((expiresAt - now) ~/ _day) {
    0 => 'Expires today',
    1 => 'Expires tomorrow',
    final days => 'Expires in $days days',
  };
}

/// How long something has waited, plain: "now", "4 min", "2 h", "3 d".
String age(int at, int now) {
  final minutes = (now - at + 30) ~/ 60;
  if (minutes < 1) return 'now';
  if (minutes < 60) return '$minutes min';
  if (minutes < 48 * 60) return '${minutes ~/ 60} h';
  return '${minutes ~/ 1440} d';
}

/// Elapsed time: "38m 05s", "1h 02m", "4s".
String duration(int seconds) {
  if (seconds < 0) seconds = 0;
  final h = seconds ~/ 3600;
  final m = seconds ~/ 60 % 60;
  final s = seconds % 60;
  String two(int n) => n.toString().padLeft(2, '0');
  if (h > 0) return '${h}h ${two(m)}m';
  if (m > 0) return '${m}m ${two(s)}s';
  return '${s}s';
}

/// Local wall-clock time, 24-hour: "14:30".
String clock(int at, int offsetMinutes) {
  final local = (at + offsetMinutes * 60) % _day;
  String two(int n) => n.toString().padLeft(2, '0');
  return '${two(local ~/ 3600)}:${two(local % 3600 ~/ 60)}';
}

/// Unix seconds of the local midnight before `at`.
int dayStart(int at, int offsetMinutes) {
  final shift = offsetMinutes * 60;
  return ((at + shift) / _day).floor() * _day - shift;
}

const _weekdays = ['Thu', 'Fri', 'Sat', 'Sun', 'Mon', 'Tue', 'Wed'];

String weekday(int at, int offsetMinutes) =>
    _weekdays[((at + offsetMinutes * 60) / _day).floor() % 7];

/// "today", "tomorrow", or the weekday.
String whenDay(int at, int now, int offsetMinutes) {
  final days =
      (dayStart(at, offsetMinutes) - dayStart(now, offsetMinutes)) ~/ _day;
  if (days <= 0) return 'today';
  if (days == 1) return 'tomorrow';
  return weekday(at, offsetMinutes);
}

// Today: what runs now and what settled, from the run history. Workers fold
// under the run that started them, so only root runs show.

/// A run that ended because someone stopped it or the machine went away.
bool stopped(api.RunHistoryRow run) =>
    run.state == api.RunHistoryState.cancelled ||
    run.state == api.RunHistoryState.interrupted;

bool _root(api.RunHistoryRow run) => run.parentRunId == null;

/// Root runs still going, the longest-running first.
List<T> running<T>(List<T> runs, api.RunHistoryRow Function(T) of) =>
    runs.where((r) => _root(of(r)) && runActive(of(r).state)).toList()
      ..sort((a, b) => of(a).createdAt.compareTo(of(b).createdAt));

bool _settled(api.RunHistoryRow run, int from) {
  final at = run.settledAt;
  return _root(run) &&
      !runActive(run.state) &&
      at != null &&
      at >= from &&
      at < from + _day;
}

/// The Done feed's runs: settled that day, failures left to Needs you.
List<T> finished<T>(List<T> runs, int from, api.RunHistoryRow Function(T) of) =>
    runs
        .where(
          (r) =>
              _settled(of(r), from) &&
              of(r).state != api.RunHistoryState.failed,
        )
        .toList()
      ..sort((a, b) => of(b).settledAt!.compareTo(of(a).settledAt!));

int failed<T>(List<T> runs, int from, api.RunHistoryRow Function(T) of) => runs
    .where(
      (r) => _settled(of(r), from) && of(r).state == api.RunHistoryState.failed,
    )
    .length;

class Group<T> {
  Group(this.name);
  final String name;
  final List<T> rows = [];
  int done = 0;
  int stopped = 0;
}

/// Finished runs by project; a bot's runs without one sit under the bot's
/// name. Biggest group first.
List<Group<T>> groups<T>(
  List<T> runs,
  api.RunHistoryRow Function(T) of,
  String? Function(T) project,
  String Function(String) bot,
) {
  final groups = <Group<T>>[];
  for (final item in runs) {
    final run = of(item);
    final name =
        project(item) ??
        (run.botId == null ? null : bot(run.botId!)) ??
        'Other';
    final group = groups.firstWhere(
      (group) => group.name == name,
      orElse: () {
        final group = Group<T>(name);
        groups.add(group);
        return group;
      },
    );
    if (stopped(run)) {
      group.stopped += 1;
    } else {
      group.done += 1;
    }
    group.rows.add(item);
  }
  // A stable sort keeps first-seen order among groups of the same size.
  final order = [for (var i = 0; i < groups.length; i++) i]
    ..sort((a, b) {
      final size = groups[b].rows.length.compareTo(groups[a].rows.length);
      return size != 0 ? size : a.compareTo(b);
    });
  return [for (final i in order) groups[i]];
}

/// "2 done · 1 stopped", only the counts that exist.
String groupCounts(Group<Object?> group) =>
    _counts([(group.done, 'done'), (group.stopped, 'stopped')]);

/// One line for the day so far; only counts that exist.
String summary(int running, int done, int stopped, int failed) => _counts([
  (running, 'running'),
  (done, 'done'),
  (stopped, 'stopped'),
  (failed, 'failed'),
]);

String _counts(List<(int, String)> parts) => [
  for (final (count, label) in parts)
    if (count > 0) '$count $label',
].join(' · ');

/// A running run's meta line: who runs it, for how long, and its workers.
String runMeta(api.RunHistoryRow run, String agent, int now) {
  final who = run.kind == api.RunHistoryKind.workflow ? 'Workflow' : agent;
  final workers = switch (run.workerCount) {
    0 => '',
    1 => '+1 worker',
    final count => '+$count workers',
  };
  return [
    who,
    duration(now - run.createdAt),
    workers,
  ].where((part) => part.isNotEmpty).join(' · ');
}

/// The Done row's second line.
String report(api.RunHistoryRow run) {
  if (stopped(run)) {
    final ran = (run.settledAt ?? run.createdAt) - run.createdAt;
    return 'Stopped after ${duration(ran)}';
  }
  return run.report ?? '';
}
