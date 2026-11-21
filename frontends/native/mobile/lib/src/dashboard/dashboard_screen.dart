// The phone dashboard: what needs you across paired machines, the day on a
// timeline, what runs now and what finished. After the web's
// `components/mobile/sidebar/dashboard.rs`.
import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter_svg/flutter_svg.dart';

import '../bot_avatar.dart';
import '../bridge.dart';
import '../color_tokens.dart';
import '../composer/choice_page.dart' show ComposerActionToast;
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import '../settings/agent_avatar.dart';
import '../settings/provider_accounts_page.dart';
import '../settings/quota_usage_page.dart';
import '../settings/schedules_page.dart';
import '../settings/secrets_page.dart';
import 'dashboard_board.dart';
import 'dashboard_sheets.dart';
import 'dashboard_style.dart';
import 'needs.dart' as needs;
import 'phone_timeline.dart';
import 'timeline.dart';

typedef DashboardAsk = ({String machineId, String askId});
typedef DashboardChat = ({String machineId, int chatId, String title});

Future<DashboardChat?> showDashboard(
  BuildContext context, {
  required KantoBridge bridge,
  required List<api.MachineSummary> machines,
  DashboardAsk? markAsk,
}) => Navigator.of(context).push<DashboardChat>(
  PageRouteBuilder<DashboardChat>(
    transitionDuration: Duration.zero,
    reverseTransitionDuration: Duration.zero,
    pageBuilder: (_, animation, secondaryAnimation) =>
        DashboardScreen(bridge: bridge, machines: machines, markAsk: markAsk),
  ),
);

/// A command this long never shows whole in a row, so Allow opens the chat.
const _wholeCommand = 40;

class DashboardScreen extends StatefulWidget {
  const DashboardScreen({
    super.key,
    required this.bridge,
    required this.machines,
    this.clock,
    this.offsetMinutes,
    this.markAsk,
  });

  final KantoBridge bridge;

  /// Every paired machine.
  final List<api.MachineSummary> machines;

  /// The time now, and the local offset from UTC; the device's by default.
  final DateTime Function()? clock;
  final int? offsetMinutes;
  final DashboardAsk? markAsk;

  @override
  State<DashboardScreen> createState() => _DashboardScreenState();
}

class _DashboardScreenState extends State<DashboardScreen>
    with TickerProviderStateMixin {
  late final DashboardBoard _board = DashboardBoard(
    bridge: widget.bridge,
    machines: widget.machines,
    clock: () => (widget.clock?.call() ?? DateTime.now()).millisecondsSinceEpoch
        .toDouble(),
    offsetMinutes:
        widget.offsetMinutes ?? DateTime.now().timeZoneOffset.inMinutes,
  );
  late final TimelineView _view = TimelineView(
    _board.clock(),
    _board.offsetMinutes,
  );
  late final AnimationController _glide = AnimationController(
    vsync: this,
    duration: glide,
  );
  double _glideFrom = 0;
  Target? _glideTarget;
  int _glideMotion = 0;
  Ticker? _fling;
  Timer? _second;

  bool _showAll = false;
  final _markedAsk = GlobalKey();
  bool _scrolledToAsk = false;

  bool _marked(needs.Need need) {
    final act = need.act;
    return act is needs.BotAskAct &&
        widget.markAsk == (machineId: need.machineId, askId: act.askId);
  }
  final Set<String> _busy = {};
  final _toast = ComposerActionToast();
  String? _stopping;

  @override
  void initState() {
    super.initState();
    _board.addListener(_changed);
    _board.start();
    _glide.addListener(_glideFrame);
    // The clock, the now line and the running times move each second.
    _second = Timer.periodic(const Duration(seconds: 1), (_) {
      _view.tick(_board.clock());
      _board.checkDay();
      _changed();
    });
  }

  @override
  void dispose() {
    _toast.clear();
    _second?.cancel();
    _fling?.dispose();
    _glide.dispose();
    _board.removeListener(_changed);
    _board.dispose();
    super.dispose();
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  /// The window moved: draw it, and read the earlier days it reaches.
  void _moved() {
    _changed();
    unawaited(_board.loadDays(_view.earlierDays()));
  }

  void _go(Target target) {
    if (phoneReducedMotion(context)) {
      _view.land(target);
      _moved();
      return;
    }
    _glideFrom = _view.start;
    _glideTarget = target;
    _glideMotion = _view.motion;
    unawaited(_glide.forward(from: 0));
  }

  void _glideFrame() {
    final target = _glideTarget;
    if (target == null) return;
    if (_view.motion != _glideMotion) {
      _glideTarget = null;
      _glide.stop();
      return;
    }
    if (_glide.value >= 1) {
      _view.land(target);
      _glideTarget = null;
    } else {
      _view.glideFrame(_glideFrom, target, easeOut(_glide.value));
    }
    _moved();
  }

  void _flingAt(double speed) {
    _view.fling();
    _fling?.dispose();
    _fling = null;
    if (phoneReducedMotion(context)) {
      _view.stop();
      _moved();
      return;
    }
    final motion = _view.motion;
    var last = Duration.zero;
    var current = speed;
    final ticker = createTicker((elapsed) {
      if (_view.motion != motion) {
        _fling?.stop();
        return;
      }
      final dt = (elapsed - last).inMicroseconds / 1000;
      last = elapsed;
      if (dt <= 0) return;
      final next = _view.flingFrame(current, dt);
      _moved();
      if (next == null) {
        _fling?.stop();
      } else {
        current = next;
      }
    });
    _fling = ticker;
    unawaited(ticker.start());
  }

  /// Steps a day; an earlier day opens around what ran on it.
  Future<void> _step(int steps) async {
    final target = _view.stepTarget(steps);
    if (target < _view.dayStart(_view.now)) {
      await _board.loadDays([(target / 1000).truncate()]);
    }
    if (!mounted) return;
    final runs = [
      for (final machine in _board.machines) ..._board.allRuns(machine),
    ];
    _go(_view.stepDay(steps, dayExtent(_view, runs, target)));
  }

  void _openChat(String machineId, int? chatId, String title) {
    if (chatId == null || chatId <= 0) return;
    final known = _board.machine(machineId).chatTitle(chatId);
    Navigator.pop(context, (
      machineId: machineId,
      chatId: chatId,
      title: known ?? title,
    ));
  }

  void _push(Widget Function() page) => unawaited(
    Navigator.of(context).push<void>(
      PageRouteBuilder<void>(
        transitionDuration: Duration.zero,
        reverseTransitionDuration: Duration.zero,
        pageBuilder: (_, animation, secondaryAnimation) => page(),
      ),
    ),
  );

  void _scheduled(String machineId) =>
      _push(() => SchedulesPage(bridge: widget.bridge, machineId: machineId));

  void _actionFailed(String message) {
    if (mounted && ModalRoute.of(context)?.isCurrent != false) {
      _toast.show(context, message);
    }
  }

  Future<void> _act(
    needs.Need need,
    Future<void> Function() call, {
    required String failure,
  }) async {
    if (_busy.contains(need.id)) return;
    _toast.clear();
    setState(() => _busy.add(need.id));
    try {
      await call();
    } catch (_) {
      _actionFailed(failure);
      return;
    } finally {
      if (mounted) setState(() => _busy.remove(need.id));
    }
    if (mounted) {
      unawaited(_board.reloadAttention(_board.machine(need.machineId)));
    }
  }

  Future<void> _answer(needs.Need need, String questionId, int option) => _act(
    need,
    () =>
        widget.bridge.answerQuestion(need.machineId, need.chatId!, questionId, [
          [option],
        ], const []),
    failure: "Couldn't send your answer. Try again.",
  );

  Future<void> _ask(needs.Need need, needs.ChoiceAct act) async {
    _toast.clear();
    final picked = await showDashboardSheet<int>(
      context,
      label: '${need.headline} asked',
      builder: (_) => AnswerSheet(
        question: need.detail,
        options: act.options,
        other: act.other,
      ),
    );
    if (picked == null || !mounted) return;
    if (picked < 0) {
      _openChat(need.machineId, need.chatId, need.headline);
    } else {
      await _answer(need, act.questionId, picked);
    }
  }

  Future<void> _stop(MachineBoard machine, api.RunHistoryRow run) async {
    if (_stopping != null) return;
    _toast.clear();
    setState(() => _stopping = run.runId);
    try {
      await widget.bridge.stopRun(machine.summary.id, run.runId);
    } catch (_) {
      _actionFailed("Couldn't stop the run. Try again.");
    } finally {
      if (mounted) setState(() => _stopping = null);
    }
  }

  Future<void> _peek(MachineBoard machine, api.RunHistoryRow run) async {
    final choice = await showDashboardSheet<RunChoice>(
      context,
      label: run.title,
      builder: (_) => RunSheet(board: _board, machine: machine, run: run),
    );
    if (!mounted) return;
    switch (choice) {
      case RunChoice.open:
        _openChat(machine.summary.id, run.chatId, run.title);
      case RunChoice.stop:
        await _stop(machine, run);
      case null:
        break;
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final count = _board.count();
    final padding = MediaQuery.paddingOf(context);
    return Semantics(
      scopesRoute: true,
      namesRoute: true,
      explicitChildNodes: true,
      label: 'Dashboard',
      child: Material(
        color: colors.page,
        child: DefaultTextStyle(
          style: pdText(colors.textPrimary),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Container(
                constraints: BoxConstraints(minHeight: 46.8 + padding.top),
                padding: EdgeInsets.fromLTRB(5.4, 3.6 + padding.top, 10.8, 3.6),
                decoration: BoxDecoration(
                  border: Border(bottom: BorderSide(color: colors.border)),
                ),
                child: Row(
                  children: [
                    PdIconButton(
                      glyph: DashGlyph.back,
                      size: 18,
                      label: 'Back from dashboard',
                      onPressed: () => Navigator.pop(context),
                    ),
                    const SizedBox(width: 7.2),
                    Expanded(
                      child: Semantics(
                        header: true,
                        child: Text(
                          'Dashboard',
                          style: pdText(
                            colors.textPrimary,
                            size: 14.4,
                            weight: FontWeight.w600,
                          ),
                        ),
                      ),
                    ),
                    if (count != null && count > 0)
                      Text(
                        '$count need you',
                        style: pdText(colors.textMuted, size: 11.7),
                      ),
                  ],
                ),
              ),
              Expanded(
                child: ListView(
                  padding: EdgeInsets.only(bottom: 21.6 + padding.bottom),
                  children: _page(context),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  List<Widget> _page(BuildContext context) {
    final colors = KantoColors.of(context);
    final now = _board.nowSeconds;
    final v = _view;
    final dayFrom = (v.shownDay / 1000).truncate();
    final today = v.isToday;
    final dayName = dayLabel(v, v.shownDay);
    final all = [
      for (final machine in _board.machines)
        for (final run in _board.allRuns(machine)) (machine: machine, run: run),
    ];
    api.RunHistoryRow of(({MachineBoard machine, api.RunHistoryRow run}) row) =>
        row.run;
    final finished = needs.finished(all, dayFrom, of);
    final stopped = finished.where((row) => needs.stopped(row.run)).length;
    final failed = needs.failed(all, dayFrom, of);
    final running = today
        ? needs.running([
            for (final machine in _board.machines)
              for (final run in machine.today) (machine: machine, run: run),
          ], of)
        : const <({MachineBoard machine, api.RunHistoryRow run})>[];
    final summary = needs.summary(
      running.length,
      finished.length - stopped,
      stopped,
      failed,
    );
    final loaded = _board.machines.every(
      (machine) => today
          ? machine.todayFrom == dayFrom
          : machine.history.containsKey(dayFrom),
    );
    final yesterday = (v.dayStart(v.now) / 1000).truncate() - 86400 == dayFrom;
    final none = today
        ? 'Nothing finished yet today.'
        : yesterday
        ? 'Nothing finished yesterday.'
        : 'Nothing finished on $dayName.';
    final ghosts = [for (final machine in _board.machines) ...machine.ghosts]
      ..sort((a, b) => a.at.compareTo(b.at));
    final next = ghosts.where((ghost) => ghost.at > _board.clock()).firstOrNull;
    final quiet = [
      if (running.isNotEmpty) '${running.length} running',
      if (next != null)
        'next: ${next.title} at ${needs.clock((next.at / 1000).floor(), _board.offsetMinutes)}',
    ].join(' · ');
    final rows = _board.rows();
    final known = _board.machines.any((machine) => machine.feed != null);
    final strips = [
      for (final machine in _board.machines)
        (machine: machine, runs: _board.allRuns(machine)),
    ];
    final bodyNone = pdText(colors.textMuted, size: 11.7);
    return [
      if (known) ..._needs(context, rows, now, quiet),
      Semantics(
        container: true,
        label: dayName,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: gutter),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Padding(
                padding: const EdgeInsets.only(top: 9),
                child: Row(
                  children: [
                    Transform.translate(
                      offset: const Offset(-9, 0),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          PdIconButton(
                            glyph: DashGlyph.left,
                            label: 'Earlier day',
                            color: colors.textMuted,
                            onPressed: v.canStepBack
                                ? () => unawaited(_step(-1))
                                : null,
                          ),
                          ConstrainedBox(
                            constraints: const BoxConstraints(minWidth: 82.8),
                            child: Padding(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 1.8,
                              ),
                              child: Text(
                                dayName,
                                textAlign: TextAlign.center,
                                style: pdText(
                                  colors.textPrimary,
                                  size: 13.5,
                                  weight: FontWeight.w600,
                                ),
                              ),
                            ),
                          ),
                          PdIconButton(
                            glyph: DashGlyph.right,
                            label: 'Later day',
                            color: colors.textMuted,
                            onPressed: today ? null : () => unawaited(_step(1)),
                          ),
                        ],
                      ),
                    ),
                    const Spacer(),
                    if (!v.following) _NowChip(onPressed: () => _go(v.goNow())),
                  ],
                ),
              ),
              if (summary.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(bottom: 3.6),
                  child: Text(
                    summary,
                    style: pdText(colors.textMuted, size: 10.8),
                  ),
                ),
              PhoneTimeline(
                view: v,
                strips: strips,
                onMoved: _moved,
                onFling: _flingAt,
                onRun: (machine, run) => unawaited(_peek(machine, run)),
                onScheduled: (machine) => _scheduled(machine.summary.id),
              ),
            ],
          ),
        ),
      ),
      if (today && running.isNotEmpty) ...[
        _Title('Running', count: '${running.length}'),
        for (final (index, row) in running.indexed)
          _bordered(index > 0, _running(context, row.machine, row.run, now)),
      ],
      _Title(
        today ? 'Done' : 'Done · $dayName',
        count: finished.isEmpty ? null : '${finished.length - stopped}',
      ),
      if (finished.isNotEmpty)
        ..._done(context, finished)
      else if (loaded)
        Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: gutter,
            vertical: 3.6,
          ),
          child: Text(none, style: bodyNone),
        ),
    ];
  }

  Widget _bordered(bool border, Widget child) => border
      ? DecoratedBox(
          decoration: BoxDecoration(
            border: Border(
              top: BorderSide(color: KantoColors.of(context).border),
            ),
          ),
          child: child,
        )
      : child;

  List<Widget> _needs(
    BuildContext context,
    List<needs.Need> rows,
    int now,
    String quiet,
  ) {
    final colors = KantoColors.of(context);
    if (rows.isEmpty) {
      return [
        Padding(
          padding: const EdgeInsets.all(gutter),
          child: CustomPaint(
            painter: DashedOutline(color: colors.strongBorder, radius: 12.6),
            child: Container(
              constraints: const BoxConstraints(minHeight: 99),
              padding: const EdgeInsets.all(18),
              alignment: Alignment.center,
              child: Semantics(
                liveRegion: true,
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text(
                      'Nothing needs you.',
                      textAlign: TextAlign.center,
                      style: pdText(colors.textSecondary, size: 13.5),
                    ),
                    if (quiet.isNotEmpty) ...[
                      const SizedBox(height: 3.6),
                      Text(
                        quiet,
                        textAlign: TextAlign.center,
                        style: pdText(colors.textMuted, size: 11.7),
                      ),
                    ],
                  ],
                ),
              ),
            ),
          ),
        ),
      ];
    }
    final total = rows.length;
    final markedIndex = rows.indexWhere(_marked);
    if (markedIndex >= 0 && !_scrolledToAsk) {
      if (markedIndex >= needs.fold) _showAll = true;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        final marked = _markedAsk.currentContext;
        if (!mounted || marked == null || _scrolledToAsk) return;
        _scrolledToAsk = true;
        unawaited(Scrollable.ensureVisible(marked, alignment: .3));
      });
    }
    final folded = !_showAll && needs.folds(total);
    final shown = folded ? rows.sublist(0, needs.fold) : rows;
    final bands = <(needs.Band, List<needs.Need>)>[];
    for (final row in shown) {
      if (bands.isNotEmpty && bands.last.$1 == row.band) {
        bands.last.$2.add(row);
      } else {
        bands.add((row.band, [row]));
      }
    }
    final headers = bands.length > 1;
    return [
      Semantics(
        container: true,
        label: 'Needs you',
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            for (final (band, group) in bands) ...[
              if (headers) _Band(_bandLabel(band)),
              for (final (index, need) in group.indexed)
                _bordered(
                  index > 0,
                  KeyedSubtree(
                    key: ValueKey(need.id),
                    child: _marked(need)
                        ? ColoredBox(
                            key: _markedAsk,
                            color: colors.selected,
                            child: _row(context, need, now),
                          )
                        : _row(context, need, now),
                  ),
                ),
            ],
            if (needs.folds(total))
              Semantics(
                button: true,
                expanded: _showAll,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTap: () => setState(() => _showAll = !_showAll),
                  child: Container(
                    constraints: const BoxConstraints(minHeight: touch),
                    decoration: BoxDecoration(
                      border: Border(top: BorderSide(color: colors.border)),
                    ),
                    child: Row(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        Text(
                          _showAll ? 'Show less' : '${total - needs.fold} more',
                          style: pdText(colors.textSecondary),
                        ),
                        const SizedBox(width: 5.4),
                        Transform.rotate(
                          angle: _showAll ? math.pi : 0,
                          child: Glyph(
                            DashGlyph.chevron,
                            color: colors.textSecondary,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
          ],
        ),
      ),
    ];
  }

  String _bandLabel(needs.Band band) => switch (band) {
    needs.Band.waiting => 'Waiting',
    needs.Band.broken => 'Broken',
    needs.Band.results => 'Results',
    needs.Band.changes => 'Changes',
    needs.Band.upkeep => 'Upkeep',
  };

  Widget _row(BuildContext context, needs.Need need, int now) {
    final colors = KantoColors.of(context);
    final machine = _board.machine(need.machineId);
    final id = need.machineId;
    final bridge = widget.bridge;
    final busy = _busy.contains(need.id);
    final expanded = _marked(need);
    VoidCallback? run(Future<void> Function() call, String failure) =>
        busy ? null : () => unawaited(_act(need, call, failure: failure));
    void open() => _openChat(id, need.chatId, need.headline);
    final actions = <Widget>[
      ...switch (need.act) {
        needs.BotAskAct(:final askId) => [
          PdButton(
            'Deny',
            onPressed: run(
              () => bridge.answerBotAsk(id, askId, false),
              "Couldn't send. Try again.",
            ),
          ),
          if (need.detail.length > _wholeCommand && !expanded)
            PdButton(
              'Allow…',
              onPressed: busy ? null : open,
            )
          else
            PdButton(
              'Allow',
              onPressed: run(
                () => bridge.answerBotAsk(id, askId, true),
                "Couldn't send. Try again.",
              ),
            ),
        ],
        final needs.ChoiceAct act => [
          PdButton(
            'Answer',
            onPressed: busy ? null : () => unawaited(_ask(need, act)),
          ),
        ],
        needs.AnswerAct() => [PdButton('Answer', onPressed: open)],
        needs.FailedAct(:final eventId) => [
          PdButton(
            'Dismiss',
            onPressed: run(
              () => bridge.attentionDismiss(id, eventId),
              "Couldn't dismiss it. Try again.",
            ),
          ),
          PdButton('Open', onPressed: open),
        ],
        needs.ConnectorAct(:final connectionId) => [
          PdButton(
            'Reconnect',
            onPressed: run(
              () => bridge.connectorReconnect(id, connectionId),
              "Couldn't reconnect. Try again.",
            ),
          ),
        ],
        needs.BlockedAct(:final scheduleId) => [
          PdButton(
            'Pause',
            onPressed: run(
              () => bridge.schedulePause(id, scheduleId),
              "Couldn't pause it. Try again.",
            ),
          ),
          PdButton('Fix', onPressed: () => _scheduled(id)),
        ],
        needs.ResultAct(:final eventId) => [
          PdButton(
            'Dismiss',
            onPressed: run(
              () => bridge.attentionDismiss(id, eventId),
              "Couldn't dismiss it. Try again.",
            ),
          ),
          // A result is seen once it's opened.
          PdButton(
            'Open',
            onPressed: () {
              unawaited(
                _act(
                  need,
                  () => bridge.attentionDismiss(id, eventId),
                  failure: "Couldn't dismiss it. Try again.",
                ),
              );
              open();
            },
          ),
        ],
        needs.ChangesAct(:final botId, :final projectId, :final merge) => [
          PdButton(
            'Discard',
            onPressed: run(
              () => bridge.discardBotChanges(id, botId, projectId),
              "Couldn't discard the changes. Try again.",
            ),
          ),
          if (need.chatId != null) PdButton('Review', onPressed: open),
          // Only a clean worktree copy merges; the machine says why when it won't.
          if (merge)
            PdButton(
              'Merge',
              onPressed: run(
                () => bridge.mergeBotChanges(id, botId, projectId),
                "Couldn't merge the changes. Try again.",
              ),
            ),
        ],
        needs.SecretAct() => [
          PdButton(
            'Replace',
            onPressed: () =>
                _push(() => SecretsPage(bridge: bridge, machineId: id)),
          ),
        ],
        needs.SignInAct() => [
          PdButton(
            'Sign in',
            onPressed: () => _push(
              () => ProviderAccountsPage(bridge: bridge, machineId: id),
            ),
          ),
        ],
        needs.QuotaAct() => [
          PdButton(
            'Usage',
            onPressed: () =>
                _push(() => QuotaUsagePage(bridge: bridge, machineId: id)),
          ),
        ],
        needs.ResetAct(:final eventId) => [
          PdButton(
            'Ignore',
            onPressed: run(
              () => bridge.attentionDismiss(id, eventId),
              "Couldn't dismiss it. Try again.",
            ),
          ),
        ],
      },
    ];
    Widget box(Widget child, {bool error = false}) => Container(
      decoration: BoxDecoration(
        border: Border.all(
          color: error ? colors.danger.withValues(alpha: .3) : colors.border,
        ),
        borderRadius: BorderRadius.circular(7.2),
      ),
      alignment: Alignment.center,
      child: child,
    );
    final face = switch (need.actor) {
      needs.BotActor(:final id) => BotAvatar(
        seed: machine.botSeed(id),
        picture: machine.botPicture(id),
        size: 25,
        attention: need.attention,
      ),
      needs.GroupActor(:final ids) => BotCluster(
        seeds: [for (final id in ids) machine.botSeed(id)],
        size: 25,
      ),
      needs.AgentActor() => AgentFace(
        name: need.headline,
        picture: machine.agentPictures[need.headline] ?? '',
        size: 20,
      ),
      needs.ErrorActor() => box(
        Glyph(DashGlyph.error, color: colors.danger),
        error: true,
      ),
      needs.KeyActor() => box(
        Glyph(DashGlyph.key, color: colors.textSecondary),
      ),
      needs.ProviderActor(:final svg) => box(
        SvgPicture.string(
          svg,
          width: 23,
          height: 23,
          theme: SvgTheme(currentColor: colors.textSecondary),
        ),
      ),
    };
    final act = need.act;
    final ask = act is needs.BotAskAct ? act : null;
    final diff = need.diff;
    final line = pdText(colors.textPrimary, height: 18 / 12.6);
    return AvatarHost(
      child: Padding(
        // The foot is a whole touch target tall, so the padding around it is less.
        padding: const EdgeInsets.fromLTRB(gutter, 10.8, gutter, 5),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            ExcludeSemantics(
              child: SizedBox.square(dimension: 25, child: face),
            ),
            const SizedBox(width: 10.8),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text.rich(
                    TextSpan(
                      children: [
                        TextSpan(
                          text: ask?.bot ?? need.headline,
                          style: const TextStyle(fontWeight: FontWeight.w600),
                        ),
                        if (ask != null)
                          TextSpan(
                            text: ' wants to ${ask.action}',
                            style: TextStyle(color: colors.textSecondary),
                          )
                        else if (need.meta.isNotEmpty)
                          TextSpan(
                            text: ' · ${need.meta}',
                            style: TextStyle(color: colors.textMuted),
                          ),
                      ],
                    ),
                    maxLines: ask == null ? 1 : 2,
                    overflow: TextOverflow.ellipsis,
                    style: line,
                  ),
                  if (ask != null && need.meta.isNotEmpty)
                    Text(
                      need.meta,
                      maxLines: expanded ? 2 : 1,
                      overflow: TextOverflow.ellipsis,
                      style: pdText(colors.textMuted, size: 11.25),
                    ),
                  const SizedBox(height: 1.8),
                  if (ask?.command case final String command when command.isNotEmpty)
                    Container(
                      padding: const EdgeInsets.symmetric(horizontal: 7.2, vertical: 4.5),
                      decoration: BoxDecoration(
                        color: colors.hover,
                        borderRadius: BorderRadius.circular(7.2),
                      ),
                      child: Text(
                        command,
                        maxLines: expanded ? null : 1,
                        overflow: expanded ? TextOverflow.visible : TextOverflow.ellipsis,
                        style: pdText(colors.textSecondary, size: 11.25, mono: true),
                      ),
                    )
                  else if (ask == null)
                  Row(
                    children: [
                      if (need.errorGlyph && need.detail.isNotEmpty) ...[
                        Glyph(DashGlyph.error, size: 12, color: colors.danger),
                        const SizedBox(width: 5.4),
                      ],
                      if (diff != null) ...[
                        Text.rich(
                          TextSpan(
                            children: [
                              TextSpan(
                                text: '+${diff.$1}',
                                style: TextStyle(color: colors.success),
                              ),
                              const TextSpan(text: ' '),
                              TextSpan(
                                text: '−${diff.$2}',
                                style: TextStyle(color: colors.danger),
                              ),
                            ],
                          ),
                          style: pdText(
                            colors.textSecondary,
                            size: 10.8,
                            weight: FontWeight.w500,
                            mono: true,
                          ),
                        ),
                        const SizedBox(width: 5.4),
                      ],
                      if (need.detail.isNotEmpty)
                        Expanded(
                          child: Text(
                            need.detail,
                            maxLines: expanded ? null : 1,
                            overflow: expanded
                                ? TextOverflow.visible
                                : TextOverflow.ellipsis,
                            softWrap: expanded,
                            style: line.copyWith(color: colors.textSecondary),
                          ),
                        ),
                    ],
                  ),
                  Row(
                    children: [
                      Expanded(
                        child: need.showsAge
                            ? _oneLine(
                                needs.age(need.since, now),
                                pdText(colors.textMuted, size: 11.7),
                              )
                            : const SizedBox.shrink(),
                      ),
                      for (final (index, action) in actions.indexed) ...[
                        if (index > 0) const SizedBox(width: 7.2),
                        action,
                      ],
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _running(
    BuildContext context,
    MachineBoard machine,
    api.RunHistoryRow run,
    int now,
  ) {
    final colors = KantoColors.of(context);
    final agent = run.agentId == null ? '' : machine.agentName(run.agentId!);
    final face = RunFace(machine: machine, run: run, size: 20, working: true);
    final step = run.step;
    return AvatarHost(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(gutter, 0, 10.8, 0),
        child: Row(
          children: [
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 9),
              child: face is KindDot
                  ? Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 6.3),
                      child: face,
                    )
                  : face,
            ),
            const SizedBox(width: 10.8),
            Expanded(
              child: Semantics(
                button: true,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTap: () =>
                      _openChat(machine.summary.id, run.chatId, run.title),
                  child: Container(
                    constraints: const BoxConstraints(minHeight: touch + 18),
                    padding: const EdgeInsets.symmetric(vertical: 9),
                    alignment: Alignment.centerLeft,
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        _oneLine(
                          run.title,
                          pdText(colors.textPrimary, weight: FontWeight.w500),
                        ),
                        if (step != null && step.isNotEmpty) ...[
                          const SizedBox(height: .9),
                          _oneLine(
                            step,
                            pdText(colors.textSecondary, size: 11.7),
                          ),
                        ],
                        const SizedBox(height: .9),
                        _oneLine(
                          needs.runMeta(run, agent, now),
                          pdText(colors.textMuted, size: 10.8),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 10.8),
            PdButton(
              'Stop',
              semantics: 'Stop ${run.title}',
              onPressed:
                  _stopping != null ||
                      run.state == api.RunHistoryState.cancelling
                  ? null
                  : () => unawaited(_stop(machine, run)),
            ),
          ],
        ),
      ),
    );
  }

  List<Widget> _done(
    BuildContext context,
    List<({MachineBoard machine, api.RunHistoryRow run})> finished,
  ) {
    final colors = KantoColors.of(context);
    final cards = needs.groups(
      finished,
      (row) => row.run,
      (row) => row.machine.project(row.run.projectId),
      _botName,
    );
    return [
      for (final group in cards) ...[
        _Band('${group.name} · ${needs.groupCounts(group)}', top: 9),
        for (final (index, row) in group.rows.indexed)
          _bordered(
            index > 0,
            KeyedSubtree(
              key: ValueKey('done:${row.run.runId}'),
              child: _doneRow(context, colors, row.machine, row.run),
            ),
          ),
      ],
    ];
  }

  String _botName(String id) {
    for (final machine in _board.machines) {
      final name = machine.botName(id);
      if (name != id) return name;
    }
    return id;
  }

  Widget _doneRow(
    BuildContext context,
    KantoColors colors,
    MachineBoard machine,
    api.RunHistoryRow run,
  ) {
    final stopped = needs.stopped(run);
    final report = needs.report(run);
    return AvatarHost(
      child: Semantics(
        button: true,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: () => _openChat(machine.summary.id, run.chatId, run.title),
          child: Container(
            constraints: const BoxConstraints(minHeight: touch),
            padding: const EdgeInsets.symmetric(
              horizontal: gutter,
              vertical: 7.2,
            ),
            child: Row(
              children: [
                SizedBox(
                  width: 37.8,
                  child: Text(
                    needs.clock(
                      run.settledAt ?? run.createdAt,
                      _board.offsetMinutes,
                    ),
                    style: pdText(
                      colors.textMuted,
                      size: 10.8,
                      weight: FontWeight.w500,
                      mono: true,
                    ),
                  ),
                ),
                const SizedBox(width: 9),
                SizedBox(
                  width: 18,
                  child: Center(
                    child: RunFace(machine: machine, run: run, size: 18),
                  ),
                ),
                const SizedBox(width: 9),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      _oneLine(
                        run.title,
                        pdText(
                          stopped ? colors.textSecondary : colors.textPrimary,
                          weight: FontWeight.w500,
                          height: 18 / 12.6,
                        ),
                      ),
                      if (report.isNotEmpty)
                        _oneLine(
                          report,
                          pdText(
                            stopped ? colors.textMuted : colors.textSecondary,
                            size: 10.8,
                            height: 18 / 10.8,
                            style: stopped ? FontStyle.italic : null,
                          ),
                        ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

Widget _oneLine(String text, TextStyle style) => Text(
  text,
  maxLines: 1,
  softWrap: false,
  overflow: TextOverflow.ellipsis,
  style: style,
);

/// `.pd-title`: a section's title with its count beside it.
class _Title extends StatelessWidget {
  const _Title(this.title, {this.count});
  final String title;
  final String? count;
  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(gutter, 16.2, gutter, 5.4),
      child: Semantics(
        header: true,
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.baseline,
          textBaseline: TextBaseline.alphabetic,
          children: [
            Text(
              title,
              style: pdText(
                colors.textPrimary,
                size: 13.5,
                weight: FontWeight.w600,
              ),
            ),
            if (count != null) ...[
              const SizedBox(width: 7.2),
              Text(count!, style: pdText(colors.textMuted, size: 10.8)),
            ],
          ],
        ),
      ),
    );
  }
}

/// `.pd-band`: a small muted header over a group of rows.
class _Band extends StatelessWidget {
  const _Band(this.label, {this.top = 12.6});
  final String label;
  final double top;
  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.fromLTRB(gutter, top, gutter, 1.8),
    child: Semantics(
      header: true,
      child: Text(
        label,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: pdText(
          KantoColors.of(context).textMuted,
          size: 10.8,
          weight: FontWeight.w500,
        ),
      ),
    ),
  );
}

/// `.pd-now`: back to the clock, with a pulsing dot.
class _NowChip extends StatefulWidget {
  const _NowChip({required this.onPressed});
  final VoidCallback onPressed;
  @override
  State<_NowChip> createState() => _NowChipState();
}

class _NowChipState extends State<_NowChip>
    with SingleTickerProviderStateMixin {
  late final AnimationController _pulse = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 1800),
  );

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (phoneReducedMotion(context)) {
      _pulse.stop();
    } else if (!_pulse.isAnimating) {
      unawaited(_pulse.repeat());
    }
  }

  @override
  void dispose() {
    _pulse.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final accent = colors.accent;
    return Semantics(
      button: true,
      label: 'Now',
      excludeSemantics: true,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: widget.onPressed,
        child: SizedBox(
          height: touch,
          child: Center(
            child: Container(
              height: 27,
              padding: const EdgeInsets.fromLTRB(9, 0, 10.8, 0),
              decoration: BoxDecoration(
                color: accent.withValues(alpha: .12),
                border: Border.all(color: accent.withValues(alpha: .45)),
                borderRadius: BorderRadius.circular(13.5),
              ),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  AnimatedBuilder(
                    animation: _pulse,
                    builder: (context, _) {
                      // The ring grows to 4.5 px and fades by 70 %.
                      final t = (_pulse.value / .7).clamp(0.0, 1.0);
                      return Container(
                        width: 5.4,
                        height: 5.4,
                        decoration: BoxDecoration(
                          color: accent,
                          shape: BoxShape.circle,
                          boxShadow: [
                            BoxShadow(
                              color: accent.withValues(alpha: .5 * (1 - t)),
                              spreadRadius: 4.5 * t,
                            ),
                          ],
                        ),
                      );
                    },
                  ),
                  const SizedBox(width: 6.3),
                  Text(
                    'Now',
                    style: pdText(accent, size: 11.7, weight: FontWeight.w600),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
