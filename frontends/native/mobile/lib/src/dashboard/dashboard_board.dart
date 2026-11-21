// The dashboard's data for every paired machine: what needs the person, the
// day's runs and the schedules due, earlier days as the timeline reaches them,
// and the names rows refer to. Each machine's event stream says when to read
// again; nothing polls.
import 'dart:async';

import 'package:flutter/foundation.dart';

import '../bot_avatar.dart' show faceSeed;
import '../bridge.dart';
import '../rust/api.dart' as api;
import 'needs.dart' as needs;
import 'timeline.dart';

/// A run and the machine it ran on.
typedef MachineRun = ({String machineId, api.RunHistoryRow run});

/// Runs per page of the run history (`MAX_PAGE`); a busy day takes a few pages.
const _page = 200;
const _pages = 5;

/// One machine's share of the dashboard.
class MachineBoard {
  MachineBoard(this.summary);
  final api.MachineSummary summary;

  /// Null until the first successful read.
  api.AttentionFeed? feed;
  List<api.BotChangeInfo> changes = const [];
  List<api.BotInfo> bots = const [];
  List<api.ProjectGroup> chats = const [];
  List<api.ProjectName> projects = const [];
  List<api.AgentChoice> agents = const [];
  Map<String, String> agentPictures = const {};

  /// The local midnight today's runs were read for, in unix seconds.
  int? todayFrom;
  List<api.RunHistoryRow> today = const [];
  int? _todayRequested;

  /// Earlier days' successfully read runs, by local midnight.
  final Map<int, List<api.RunHistoryRow>> history = {};
  List<Ghost> ghosts = const [];

  String get label =>
      summary.label.trim().isEmpty ? 'This machine' : summary.label;

  String botName(String id) {
    for (final bot in bots) {
      if (bot.id == id) return bot.name;
    }
    return id;
  }

  String botSeed(String id) {
    for (final bot in bots) {
      if (bot.id == id) return faceSeed(bot);
    }
    return id;
  }

  String botPicture(String id) {
    for (final bot in bots) {
      if (bot.id == id) return bot.icon;
    }
    return '';
  }

  String agentName(String id) {
    for (final agent in agents) {
      if (agent.id == id) return agent.name;
    }
    return id;
  }

  /// Who ran a run: its bot, else its agent.
  String runner(api.RunHistoryRow run) => run.botId != null
      ? botName(run.botId!)
      : run.agentId == null
      ? ''
      : agentName(run.agentId!);

  /// A project's name under a directory id or a saved project id.
  String? project(String? id) {
    if (id == null) return null;
    for (final name in projects) {
      if (name.id == id) return name.name;
    }
    for (final group in chats) {
      if (group.projectId?.toString() == id) return group.title;
    }
    return null;
  }

  /// The bots in each group chat (more than one bot), by chat id.
  Map<int, List<String>> get groups => {
    for (final group in chats)
      for (final chat in group.chats)
        if (chat.botIds.length > 1) chat.id: chat.botIds,
  };

  String? chatTitle(int id) {
    for (final group in chats) {
      for (final chat in group.chats) {
        if (chat.id == id) return chat.title;
      }
    }
    return null;
  }

  needs.Names names(int now, int offsetMinutes) {
    // The agent working in each chat, from the run it reports as active.
    final agents = <int, String>{};
    for (final group in chats) {
      for (final chat in group.chats) {
        final run = chat.runningRunId;
        if (run == null) continue;
        for (final row in today) {
          if (row.runId == run && row.agentId != null) {
            agents[chat.id] = agentName(row.agentId!);
          }
        }
      }
    }
    return needs.Names(
      bots: {for (final bot in bots) bot.id: bot.name},
      projects: {
        for (final group in chats)
          if (group.projectId != null) '${group.projectId}': group.title,
        for (final name in projects) name.id: name.name,
      },
      agents: agents,
      chats: {
        for (final group in chats)
          for (final chat in group.chats) chat.id: chat.title,
      },
      groups: groups,
      now: now,
      offsetMinutes: offsetMinutes,
    );
  }
}

enum _ReadKind { attention, today }

class _ReadAttempt {
  Timer? retry;
}

class DashboardBoard extends ChangeNotifier {
  DashboardBoard({
    required this.bridge,
    required List<api.MachineSummary> machines,
    required this.clock,
    required this.offsetMinutes,
  }) : machines = [for (final machine in machines) MachineBoard(machine)];

  final KantoBridge bridge;
  final List<MachineBoard> machines;

  /// Milliseconds since the epoch.
  final double Function() clock;
  final int offsetMinutes;

  final List<StreamSubscription<api.MachineUpdate>> _watches = [];
  final Map<String, Timer> _attention = {};
  final Map<String, Timer> _runs = {};
  final Map<(MachineBoard, Object), _ReadAttempt> _reads = {};
  final Map<String, Timer> _labels = {};
  bool _disposed = false;

  int get nowSeconds => clock() ~/ 1000;

  void start() {
    for (final machine in machines) {
      unawaited(_names(machine));
      unawaited(reloadAttention(machine));
      unawaited(reloadRuns(machine));
      // A burst of events reads once it settles: the list after 300 ms, runs after 700 ms.
      _watches.add(
        bridge.watchMachine(machine.summary.id).listen((update) {
          switch (update) {
            case api.MachineUpdate_AttentionChanged():
              _later(_attention, machine, 300, reloadAttention);
            case api.MachineUpdate_RunChanged():
              _later(_runs, machine, 700, reloadRuns);
            // A bot run that ended may have left changes in its copy.
            case api.MachineUpdate_RunSettled():
              _later(_runs, machine, 700, reloadRuns);
              _later(_attention, machine, 300, reloadAttention);
            case api.MachineUpdate_DataChanged(:final machineId, :final domain):
              if (machineId != machine.summary.id) break;
              if (domain == api.PhoneChangeDomain.all ||
                  domain == api.PhoneChangeDomain.sidebar) {
                _later(_labels, machine, 300, _names);
                _later(_attention, machine, 300, reloadAttention);
              }
              if (domain == api.PhoneChangeDomain.all) {
                _later(_runs, machine, 700, reloadRuns);
              }
            case api.MachineUpdate_WorkersChanged() ||
                api.MachineUpdate_Reconnecting() || api.MachineUpdate_Ended():
              break;
          }
        }, onError: (Object _) {}),
      );
    }
  }

  void _later(
    Map<String, Timer> timers,
    MachineBoard machine,
    int ms,
    Future<void> Function(MachineBoard) load,
  ) {
    timers[machine.summary.id]?.cancel();
    timers[machine.summary.id] = Timer(
      Duration(milliseconds: ms),
      () => unawaited(load(machine)),
    );
  }

  @override
  void dispose() {
    _disposed = true;
    for (final watch in _watches) {
      unawaited(watch.cancel());
    }
    for (final timer in [
      ..._attention.values,
      ..._runs.values,
      ..._labels.values,
    ]) {
      timer.cancel();
    }
    for (final read in _reads.values) {
      read.retry?.cancel();
    }
    _reads.clear();
    super.dispose();
  }

  void _changed() {
    if (!_disposed) notifyListeners();
  }

  Future<T?> _try<T>(Future<T> Function() call) async {
    try {
      return await call();
    } catch (_) {
      return null;
    }
  }

  /// Retry only after a failed read. A newer request for the same resource
  /// cancels the retry and owns its result, even if the old call is in flight.
  Future<void> _read<T>(
    (MachineBoard, Object) key,
    Future<T> Function() load,
    bool Function(T) apply, {
    bool Function()? stillWanted,
  }) {
    if (_disposed) return Future.value();
    _reads[key]?.retry?.cancel();
    final read = _reads[key] = _ReadAttempt();
    bool current() => _reads[key] == read && (stillWanted?.call() ?? true);

    Future<void> attempt(int seconds) async {
      if (!current()) return;
      final result = await load();
      if (!current()) return;
      if (apply(result)) {
        _reads.remove(key);
      } else {
        read.retry = Timer(
          Duration(seconds: seconds),
          () => unawaited(attempt(seconds >= 15 ? 30 : seconds * 2)),
        );
      }
    }

    return attempt(1);
  }

  /// Bots, projects and agents: what rows name.
  Future<void> _names(MachineBoard machine) async {
    final id = machine.summary.id;
    final (bots, projects, agents, profiles) = await (
      _try(() => bridge.listBots(id)),
      _try(() => bridge.projectNames(id)),
      _try(() => bridge.agents(id)),
      _try(() => bridge.agentRows(id)),
    ).wait;
    machine.bots = bots ?? machine.bots;
    machine.projects = projects ?? machine.projects;
    machine.agents = agents ?? machine.agents;
    if (profiles != null) {
      machine.agentPictures = {for (final agent in profiles) agent.name: agent.icon};
    }
    _changed();
  }

  /// The attention list and the bot copies waiting, read again after acting on a row.
  Future<void> reloadAttention(MachineBoard machine) {
    final id = machine.summary.id;
    return _read(
      (machine, _ReadKind.attention),
      () => (
        _try(() => bridge.attentionList(id)),
        _try(() => bridge.listBotChanges(id)),
        _try(() => bridge.listChats(id)),
      ).wait,
      (result) {
        final (feed, changes, chats) = result;
        machine.feed = feed ?? machine.feed;
        machine.changes = changes ?? machine.changes;
        machine.chats = chats ?? machine.chats;
        if (feed != null || changes != null || chats != null) _changed();
        return feed != null && changes != null && chats != null;
      },
    );
  }

  /// Today's runs and the schedules due within a day.
  Future<void> reloadRuns(MachineBoard machine) {
    final id = machine.summary.id;
    int today() => needs.dayStart(nowSeconds, offsetMinutes);
    final from = machine._todayRequested = today();
    return _read(
      (machine, _ReadKind.today),
      () => (
        _try(() => _dayRuns(id, from)),
        _try(() => bridge.schedulesList(id)),
      ).wait,
      (result) {
        final (runs, schedules) = result;
        if (runs != null) {
          machine.today = runs;
          machine.todayFrom = from;
        }
        if (schedules != null) machine.ghosts = _ghosts(schedules);
        if (runs != null || schedules != null) _changed();
        return runs != null;
      },
      stillWanted: () => from == today(),
    );
  }

  List<Ghost> _ghosts(List<api.ScheduleRow> schedules) {
    final now = nowSeconds;
    return [
      for (final schedule in schedules)
        if (!schedule.paused &&
            schedule.nextAt != null &&
            schedule.nextAt! - now >= 0 &&
            schedule.nextAt! - now <= 86400)
          Ghost(
            id: schedule.id,
            title: schedule.name,
            bot: schedule.botId,
            at: schedule.nextAt! * 1000.0,
          ),
    ]..sort((a, b) => a.at.compareTo(b.at));
  }

  Future<List<api.RunHistoryRow>> _dayRuns(String machineId, int from) async {
    final runs = <api.RunHistoryRow>[];
    int? before;
    for (var i = 0; i < _pages; i++) {
      final page = await bridge.runsList(
        machineId,
        from: from,
        to: from + 86400,
        before: before,
        limit: _page,
      );
      runs.addAll(page.runs);
      before = page.nextBefore;
      if (before == null) break;
    }
    return runs;
  }

  /// Reads each day in `days` (local midnights, unix seconds) once it is reached.
  Future<void> loadDays(List<int> days) async {
    final loads = <Future<void>>[];
    for (final machine in machines) {
      for (final day in days) {
        final key = (machine, day);
        if (machine.history.containsKey(day) || _reads.containsKey(key)) {
          continue;
        }
        loads.add(
          _read(key, () => _try(() => _dayRuns(machine.summary.id, day)), (
            runs,
          ) {
            if (runs == null) return false;
            machine.history[day] = runs;
            _changed();
            return true;
          }),
        );
      }
    }
    await Future.wait(loads);
  }

  /// When today's runs were read for an earlier midnight, the day turned: read again.
  void checkDay() {
    final from = needs.dayStart(nowSeconds, offsetMinutes);
    for (final machine in machines) {
      if (machine._todayRequested != from) {
        unawaited(reloadRuns(machine));
      }
    }
  }

  MachineBoard machine(String id) =>
      machines.firstWhere((machine) => machine.summary.id == id);

  /// Every row in list order across machines.
  List<needs.Need> rows() {
    final now = nowSeconds;
    final rows = [
      for (final machine in machines)
        if (machine.feed != null)
          ...needs.needs(
            machine.summary.id,
            machine.feed!,
            machine.changes,
            machine.names(now, offsetMinutes),
          ),
    ]..sort(needs.compareNeeds);
    return rows;
  }

  /// Null while no list is known; else the rows plus waiting copies.
  int? count() {
    var known = false;
    var count = 0;
    for (final machine in machines) {
      final feed = machine.feed;
      if (feed == null) continue;
      known = true;
      final typedCopies = feed.rows
          .where((row) => row.kind is api.AttentionKind_Changes)
          .length;
      count += feed.count - typedCopies + machine.changes.length;
    }
    return known ? count : null;
  }

  /// A machine's runs as the timeline knows them: today's, then earlier days'.
  List<api.RunHistoryRow> allRuns(MachineBoard machine) =>
      merged(machine.today, machine.history);
}
