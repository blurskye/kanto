// The phone's timeline: a strip per machine on a window you swipe through
// (with a fling) and pinch to zoom. Bars carry no side labels; tap one for its
// sheet. After the web's `components/mobile/sidebar/dashboard/timeline.rs`,
// drawn at the phone's 90 %.
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';

import '../bot_avatar.dart';
import '../color_tokens.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import 'dashboard_board.dart';
import 'dashboard_style.dart';
import 'needs.dart' as needs;
import 'timeline.dart';

/// Row pitch and bar height.
const double pitch = 21.6;
const double barHeight = 16.2;

/// The lane label's line: 10.8 px text.
const double _labelLine = 13.5;

String _clock(double at, int offset) =>
    needs.clock((at / 1000).floor(), offset);

/// A machine's lane as drawn.
class Lane {
  Lane({
    required this.rows,
    required this.near,
    required this.labelled,
    required this.counts,
    required this.height,
  });
  final List<List<api.RunHistoryRow>> rows;
  final List<Ghost> near;
  final Set<String> labelled;
  final String counts;
  final double height;
}

/// What the strip draws for `runs` and `ghosts` in a track `width` px wide:
/// the lane (none when nothing ran and nothing is due) and the ghosts for the
/// Later line.
(Lane?, List<Ghost>) lane(
  TimelineView v,
  List<api.RunHistoryRow> runs,
  List<Ghost> ghosts,
  double width,
) {
  final now = v.now;
  double endOf(api.RunHistoryRow run) => runEnd(run) ?? now;
  final offset = v.offsetMinutes;
  // A ghost label's width: padding, avatar, then the clock and title.
  double room(Ghost ghost) =>
      10.8 +
      (ghost.bot != null ? 14.4 : 0) +
      5.76 * (_clock(ghost.at, offset).length + 1 + ghost.title.length);
  bool flip(Ghost ghost) => v.at(ghost.at) > 60;
  Lane? drawn;
  if (runs.isNotEmpty || ghosts.isNotEmpty) {
    final rows = [
      for (final row in packRows(runs, (run) => (runStart(run), endOf(run))))
        [
          for (final run in row)
            if (v.touches(runStart(run), endOf(run), 0)) run,
        ],
    ];
    final near = [
      for (final ghost in ghosts)
        if (ghost.at >= v.start && ghost.at <= v.end) ghost,
    ];
    final d = v.shownDay;
    final onDay = [
      for (final run in runs)
        if (run.parentRunId == null &&
            endOf(run) >= d &&
            runStart(run) < d + day)
          run,
    ];
    final live = onDay.where((run) => runEnd(run) == null).length;
    final done = onDay
        .where(
          (run) =>
              runEnd(run) != null && run.state == api.RunHistoryState.completed,
        )
        .length;
    final counts = [
      if (live > 0) '$live running',
      if (done > 0) '$done done',
    ].join(' · ');
    final used = rows.lastIndexWhere((row) => row.isNotEmpty) + 1;
    // Labels that would run into each other give way: the nearest keeps its
    // label, the rest are markers.
    final labelled = labelledGhosts(
      near,
      (ghost) => v.at(ghost.at) / 100 * width,
      (ghost) => math.min(room(ghost), width * .58),
      flip,
    );
    drawn = Lane(
      rows: rows,
      near: near,
      labelled: labelled,
      counts: counts,
      height: math.max(used + (near.isEmpty ? 0 : 1), 1) * pitch + 5.4,
    );
  }
  // Later: what's past the window, plus the ghosts in view that are only markers.
  final later = [
    if (drawn != null)
      for (final ghost in drawn.near)
        if (!drawn.labelled.contains(ghost.id)) ghost,
    if (v.isToday)
      for (final ghost in ghosts)
        if (ghost.at > v.end) ghost,
  ]..sort((a, b) => a.at.compareTo(b.at));
  return (drawn, later);
}

/// Half the ticks carry a label on a phone; the one under the now tag stays quiet.
List<(double, bool, String)> axis(TimelineView v, double width) {
  final midnights = v.midnights();
  final ticks = v.ticks();
  final few = ticks.length <= 6;
  return [
    for (final (index, tick) in ticks.indexed)
      if (_axisShown(v, width, tick, midnights.contains(tick), index, few))
        (
          tick,
          midnights.contains(tick),
          midnights.contains(tick)
              ? dayLabel(v, tick)
              : _clock(tick, v.offsetMinutes),
        ),
  ];
}

bool _axisShown(
  TimelineView v,
  double width,
  double tick,
  bool isDay,
  int index,
  bool few,
) {
  final nearNow =
      v.showsNow &&
      (v.at(tick) - v.at(v.now)).abs() / 100 * width < (isDay ? 57.6 : 30.6);
  return (isDay || index.isEven || few) && !nearNow;
}

/// How a run ended, or that it still runs: the sheet's word and the bar's look.
enum Outcome {
  live('Running'),
  failed('Failed'),
  stopped('Stopped'),
  done('Done');

  const Outcome(this.word);
  final String word;
}

Outcome outcome(api.RunHistoryRow run) {
  if (runEnd(run) == null) return Outcome.live;
  if (run.state == api.RunHistoryState.failed) return Outcome.failed;
  if (needs.stopped(run)) return Outcome.stopped;
  return Outcome.done;
}

String kindLabel(api.RunHistoryKind kind) => switch (kind) {
  api.RunHistoryKind.chat => 'Chat',
  api.RunHistoryKind.subagent => 'Subagent',
  api.RunHistoryKind.bot => 'Bot',
  api.RunHistoryKind.workflow => 'Workflow',
};

/// One machine's strip: its runs and ghosts.
typedef Strip = ({MachineBoard machine, List<api.RunHistoryRow> runs});

/// The timeline under the day row. The window is the parent's: it ticks it,
/// steps days and runs the glide and fling, and is told when a gesture moved it.
class PhoneTimeline extends StatefulWidget {
  const PhoneTimeline({
    super.key,
    required this.view,
    required this.strips,
    required this.onMoved,
    required this.onFling,
    required this.onRun,
    required this.onScheduled,
  });

  final TimelineView view;
  final List<Strip> strips;

  /// A gesture moved the window.
  final VoidCallback onMoved;

  /// A touch drag let go while moving, at this speed in ms of time per ms.
  final ValueChanged<double> onFling;
  final void Function(MachineBoard machine, api.RunHistoryRow run) onRun;
  final ValueChanged<MachineBoard> onScheduled;

  @override
  State<PhoneTimeline> createState() => _PhoneTimelineState();
}

/// Something tappable on the track, in the body's coordinates.
typedef _Target = ({Rect rect, VoidCallback open});

class _PhoneTimelineState extends State<PhoneTimeline>
    with SingleTickerProviderStateMixin {
  final _touches = Touches();
  late final AnimationController _sheen = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 2800),
  );
  List<_Target> _targets = const [];
  double _width = 351;

  @override
  void dispose() {
    _sheen.dispose();
    super.dispose();
  }

  double get _ms => DateTime.now().millisecondsSinceEpoch.toDouble();

  void _down(PointerDownEvent event) {
    final view = widget.view;
    if (!_touches.active && view.moving) {
      view.stop();
      widget.onMoved();
    }
    _touches.down(
      event.pointer,
      event.localPosition.dx,
      event.localPosition.dy,
      _ms,
      _width,
      view,
    );
  }

  void _move(PointerMoveEvent event) {
    if (!_touches.active) return;
    final view = widget.view;
    final (start, span) = (view.start, view.span);
    _touches.movedTo(
      event.pointer,
      event.localPosition.dx,
      event.localPosition.dy,
      _ms,
      _width,
      view,
    );
    if (view.start != start || view.span != span) widget.onMoved();
  }

  void _up(PointerUpEvent event) {
    final speed = _touches.up(
      event.pointer,
      _ms,
      event.kind != PointerDeviceKind.mouse,
      _width,
      widget.view,
    );
    if (speed != null) widget.onFling(speed);
  }

  /// A tap opens the bar or ghost nearest to it, within half a touch target;
  /// the tap that ends a swipe opens nothing.
  void _tap(TapUpDetails details) {
    if (_touches.takeMoved()) return;
    final at = details.localPosition;
    _Target? best;
    var distance = double.infinity;
    for (final target in _targets) {
      final dx = math.max(
        0.0,
        math.max(target.rect.left - at.dx, at.dx - target.rect.right),
      );
      final dy = math.max(
        0.0,
        math.max(target.rect.top - at.dy, at.dy - target.rect.bottom),
      );
      final d = math.sqrt(dx * dx + dy * dy);
      if (d < distance) {
        distance = d;
        best = target;
      }
    }
    if (best != null && distance <= (touch - barHeight) / 2) best.open();
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final reduced = phoneReducedMotion(context);
    return LayoutBuilder(
      builder: (context, constraints) {
        _width = math.max(constraints.maxWidth, 1);
        final v = widget.view;
        final track = _width;
        final now = v.now;
        final lanes = <(MachineBoard, Lane)>[];
        final later = <(MachineBoard, Ghost)>[];
        for (final strip in widget.strips) {
          final ghosts = [
            for (final ghost in strip.machine.ghosts)
              if (ghost.at > now) ghost,
          ];
          final (drawn, rest) = lane(v, strip.runs, ghosts, track);
          if (drawn != null) lanes.add((strip.machine, drawn));
          later.addAll([for (final ghost in rest) (strip.machine, ghost)]);
        }
        later.sort((a, b) => a.$2.at.compareTo(b.$2.at));
        final live = lanes.any(
          (lane) =>
              lane.$2.rows.any((row) => row.any((r) => runEnd(r) == null)),
        );
        if (live && !reduced) {
          if (!_sheen.isAnimating) _sheen.repeat();
        } else if (_sheen.isAnimating) {
          _sheen.stop();
        }
        final ticks = [
          for (final tick in v.ticks()) (tick, v.midnights().contains(tick)),
        ];
        final targets = <_Target>[];
        final children = <Widget>[];
        var top = 0.0;
        final laneTops = <double>[];
        for (final (machine, drawn) in lanes) {
          laneTops.add(top);
          final trackTop = top + 1 + 5.4 + _labelLine + 1.8;
          children.add(
            Positioned(
              left: 0,
              right: 0,
              top: top + 1 + 5.4,
              height: _labelLine,
              child: _LaneLabel(name: machine.label, counts: drawn.counts),
            ),
          );
          children.add(
            Positioned(
              left: 0,
              width: track,
              top: trackTop,
              height: drawn.height,
              child: ClipRect(
                child: Stack(
                  clipBehavior: Clip.none,
                  children: _track(
                    context,
                    machine,
                    drawn,
                    track,
                    trackTop,
                    targets,
                    reduced,
                  ),
                ),
              ),
            ),
          );
          top = trackTop + drawn.height + 3.6;
        }
        final quiet = lanes.isEmpty;
        final height = quiet ? 18 + 13.5 * 1.5 + 10.8 : top;
        _targets = targets;
        final nowAt = v.at(now) / 100 * track;
        final body = SizedBox(
          height: height,
          child: Stack(
            clipBehavior: Clip.none,
            children: [
              Positioned.fill(
                child: CustomPaint(
                  painter: _BackPainter(
                    lanes: [
                      for (final (index, (_, drawn)) in lanes.indexed)
                        (laneTops[index], drawn.height),
                    ],
                    grid: [
                      for (final (tick, isDay) in ticks)
                        (v.at(tick) / 100 * track, isDay),
                    ],
                    future: v.showsNow
                        ? nowAt
                        : now < v.start
                        ? 0
                        : null,
                    border: colors.border,
                    strong: colors.strongBorder,
                  ),
                ),
              ),
              if (quiet)
                Positioned.fill(
                  child: Padding(
                    padding: const EdgeInsets.only(top: 18, bottom: 10.8),
                    child: Text(
                      'Nothing has run yet.',
                      textAlign: TextAlign.center,
                      style: pdText(colors.textMuted, size: 10.8, height: 1.5),
                    ),
                  ),
                ),
              ...children,
              if (v.showsNow)
                Positioned(
                  left: nowAt,
                  top: 0,
                  bottom: 0,
                  width: 1,
                  child: IgnorePointer(
                    child: ColoredBox(
                      color: colors.textPrimary.withValues(alpha: .85),
                    ),
                  ),
                ),
            ],
          ),
        );
        return Padding(
          padding: const EdgeInsets.only(top: 3.6),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _Axis(view: v, width: track),
              const SizedBox(height: 1.8),
              Semantics(
                label: 'Timeline. Swipe to pan, pinch to zoom.',
                child: Listener(
                  onPointerDown: _down,
                  onPointerMove: _move,
                  onPointerUp: _up,
                  onPointerCancel: (_) => _touches.cancel(),
                  child: RawGestureDetector(
                    behavior: HitTestBehavior.opaque,
                    gestures: {
                      TapGestureRecognizer:
                          GestureRecognizerFactoryWithHandlers<
                            TapGestureRecognizer
                          >(
                            () => TapGestureRecognizer(),
                            (recognizer) => recognizer.onTapUp = _tap,
                          ),
                      _TrackRecognizer:
                          GestureRecognizerFactoryWithHandlers<
                            _TrackRecognizer
                          >(
                            () => _TrackRecognizer(),
                            (recognizer) => recognizer.onLost = _touches.cancel,
                          ),
                    },
                    child: body,
                  ),
                ),
              ),
              if (later.isNotEmpty) _later(context, later),
            ],
          ),
        );
      },
    );
  }

  List<Widget> _track(
    BuildContext context,
    MachineBoard machine,
    Lane drawn,
    double track,
    double trackTop,
    List<_Target> targets,
    bool reduced,
  ) {
    final v = widget.view;
    final now = v.now;
    final offset = v.offsetMinutes;
    double endOf(api.RunHistoryRow run) => runEnd(run) ?? now;
    // A bar that began before the window is drawn from the edge, cut flat,
    // with its title in the part you can see.
    bool cut(api.RunHistoryRow run) =>
        runStart(run) < v.start && endOf(run) > v.start;
    double shownFrom(api.RunHistoryRow run) =>
        cut(run) ? v.start : runStart(run);
    double shownPx(api.RunHistoryRow run) =>
        (endOf(run) - shownFrom(run)) / v.span * track;
    bool titled(api.RunHistoryRow run) =>
        shownPx(run) >= math.min(18 + 5.85 * run.title.length, 64.8);
    final children = <Widget>[];
    for (final (row, runs) in drawn.rows.indexed) {
      for (final run in runs) {
        final left = v.at(shownFrom(run)) / 100 * track;
        final width = math.max(7.2, shownPx(run));
        final top = row * pitch + 2.7;
        final shown = Rect.fromLTWH(
          left,
          trackTop + top,
          width,
          barHeight,
        ).intersect(Rect.fromLTWH(0, trackTop, track, drawn.height));
        if (!shown.isEmpty) {
          targets.add((rect: shown, open: () => widget.onRun(machine, run)));
        }
        final result = outcome(run);
        children.add(
          Positioned(
            key: ValueKey('bar:${run.runId}'),
            left: left,
            top: top,
            width: width,
            height: barHeight,
            child: Semantics(
              button: true,
              label:
                  '${run.title}, ${kindLabel(run.kind)}, ${result.word}, '
                  '${needs.duration((endOf(run) - runStart(run)) ~/ 1000)}',
              child: _Bar(
                kind: kindColor(context, run.kind),
                outcome: result,
                cut: cut(run),
                sheen: reduced ? null : _sheen,
                children: [
                  if (run.botId != null)
                    BotAvatar(
                      seed: machine.botSeed(run.botId!),
                      size: 11,
                      working: result == Outcome.live,
                    ),
                  if (result == Outcome.failed)
                    const Glyph(DashGlyph.error, size: 9, color: Colors.white),
                  if (titled(run))
                    Flexible(
                      child: Text(
                        run.title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        softWrap: false,
                        style:
                            pdText(
                              result == Outcome.stopped
                                  ? KantoColors.of(context).textSecondary
                                  : Colors.white,
                              size: 9.9,
                              weight: FontWeight.w500,
                            ).copyWith(
                              shadows: result == Outcome.stopped
                                  ? null
                                  : const [
                                      Shadow(
                                        color: Color(0x40000000),
                                        offset: Offset(0, 1),
                                        blurRadius: 1,
                                      ),
                                    ],
                            ),
                      ),
                    ),
                ],
              ),
            ),
          ),
        );
      }
    }
    final ghostTop = drawn.height - 5.4 - pitch + 2.7;
    for (final ghost in drawn.near) {
      final x = v.at(ghost.at) / 100 * track;
      final text = '${_clock(ghost.at, offset)} ${ghost.title}';
      if (drawn.labelled.contains(ghost.id)) {
        final flip = v.at(ghost.at) > 60;
        final maxWidth = track * .58;
        final room = math.min(
          10.8 + (ghost.bot != null ? 14.4 : 0) + 5.76 * text.length,
          maxWidth,
        );
        targets.add((
          rect: Rect.fromLTWH(
            flip ? x - room : x,
            trackTop + ghostTop,
            room,
            barHeight,
          ),
          open: () => widget.onScheduled(machine),
        ));
        final label = _GhostLabel(
          text: text,
          flip: flip,
          face: ghost.bot == null
              ? null
              : BotAvatar(seed: machine.botSeed(ghost.bot!), size: 11),
        );
        children.add(
          flip
              ? Positioned(
                  key: ValueKey('ghost:${ghost.id}'),
                  right: track - x,
                  top: ghostTop,
                  height: barHeight,
                  child: ConstrainedBox(
                    constraints: BoxConstraints(maxWidth: maxWidth),
                    child: label,
                  ),
                )
              : Positioned(
                  key: ValueKey('ghost:${ghost.id}'),
                  left: x,
                  top: ghostTop,
                  height: barHeight,
                  child: ConstrainedBox(
                    constraints: BoxConstraints(maxWidth: maxWidth),
                    child: label,
                  ),
                ),
        );
      } else {
        targets.add((
          rect: Rect.fromLTWH(x - 5.4, trackTop + ghostTop, 10.8, barHeight),
          open: () => widget.onScheduled(machine),
        ));
        children.add(
          Positioned(
            key: ValueKey('mark:${ghost.id}'),
            left: x - 5.4,
            top: ghostTop - 2.7,
            width: 10.8,
            height: barHeight + 5.4,
            child: Semantics(
              button: true,
              label: text,
              child: Center(
                child: Container(
                  width: 1.8,
                  decoration: BoxDecoration(
                    color: KantoColors.of(context).textSecondary,
                    borderRadius: BorderRadius.circular(1),
                  ),
                ),
              ),
            ),
          ),
        );
      }
    }
    return children;
  }

  Widget _later(BuildContext context, List<(MachineBoard, Ghost)> later) {
    final colors = KantoColors.of(context);
    final (machine, first) = later.first;
    final style = pdText(colors.textMuted, size: 10.8);
    Widget line(Widget child) =>
        Padding(padding: const EdgeInsets.only(top: 7.2), child: child);
    return Container(
      margin: const EdgeInsets.only(top: 5.4),
      decoration: BoxDecoration(
        border: Border(top: BorderSide(color: colors.border)),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          line(Text('Later · ', style: style)),
          // The Later button's hit area is a whole touch target tall.
          Flexible(
            child: Semantics(
              button: true,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: () => widget.onScheduled(machine),
                child: SizedBox(
                  height: touch,
                  child: line(
                    Text(
                      '${_clock(first.at, widget.view.offsetMinutes)} ${first.title}',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: style.copyWith(color: colors.textSecondary),
                    ),
                  ),
                ),
              ),
            ),
          ),
          if (later.length > 1)
            line(Text(' · +${later.length - 1}', style: style)),
        ],
      ),
    );
  }
}

/// Claims horizontal swipes and pinches from the page scroll, which keeps
/// vertical drags; when another gesture wins, the fingers are let go, as a
/// browser's pointercancel does.
class _TrackRecognizer extends OneSequenceGestureRecognizer {
  VoidCallback? onLost;
  final Map<int, Offset> _from = {};
  bool _accepted = false;

  @override
  void addAllowedPointer(PointerDownEvent event) {
    super.addAllowedPointer(event);
    _from[event.pointer] = event.position;
    // A second finger pinches.
    if (_from.length > 1) resolve(GestureDisposition.accepted);
  }

  @override
  void handleEvent(PointerEvent event) {
    if (event is PointerMoveEvent && !_accepted) {
      final from = _from[event.pointer];
      if (from != null) {
        final moved = event.position - from;
        if (moved.dx.abs() > kTouchSlop && moved.dx.abs() > moved.dy.abs()) {
          resolve(GestureDisposition.accepted);
        }
      }
    }
    if (event is PointerUpEvent || event is PointerCancelEvent) {
      _from.remove(event.pointer);
      stopTrackingPointer(event.pointer);
    }
  }

  @override
  void acceptGesture(int pointer) => _accepted = true;

  @override
  void rejectGesture(int pointer) {
    _from.remove(pointer);
    stopTrackingPointer(pointer);
    onLost?.call();
  }

  @override
  void didStopTrackingLastPointer(int pointer) {
    if (!_accepted) resolve(GestureDisposition.rejected);
    _accepted = false;
    _from.clear();
  }

  @override
  String get debugDescription => 'timeline';
}

class _LaneLabel extends StatelessWidget {
  const _LaneLabel({required this.name, required this.counts});
  final String name;
  final String counts;
  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Text.rich(
      TextSpan(
        children: [
          TextSpan(
            text: name,
            style: pdText(
              colors.textPrimary,
              size: 10.8,
              weight: FontWeight.w600,
            ),
          ),
          if (counts.isNotEmpty) ...[
            const WidgetSpan(child: SizedBox(width: 7.2)),
            TextSpan(text: counts, style: pdText(colors.textMuted, size: 9.9)),
          ],
        ],
      ),
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      strutStyle: const StrutStyle(
        fontSize: 10.8,
        height: _labelLine / 10.8,
        forceStrutHeight: true,
      ),
    );
  }
}

/// The axis: tick labels and, while now is in view, the now tag.
class _Axis extends StatelessWidget {
  const _Axis({required this.view, required this.width});
  final TimelineView view;
  final double width;
  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final v = view;
    return SizedBox(
      height: 19.8,
      child: ClipRect(
        child: Stack(
          clipBehavior: Clip.none,
          children: [
            for (final (tick, isDay, label) in axis(v, width))
              Positioned(
                key: ValueKey(tick),
                left: v.at(tick) / 100 * width,
                top: 2.7,
                child: FractionalTranslation(
                  translation: Offset(v.at(tick) < 5 ? 0 : -.5, 0),
                  child: Text(
                    label,
                    softWrap: false,
                    style: pdText(
                      isDay ? colors.textSecondary : colors.textMuted,
                      size: 9,
                      weight: isDay ? FontWeight.w600 : FontWeight.w500,
                      mono: true,
                    ),
                  ),
                ),
              ),
            if (v.showsNow)
              Positioned(
                left: v.at(v.now) / 100 * width,
                top: 0,
                child: FractionalTranslation(
                  translation: const Offset(-.5, 0),
                  child: Container(
                    height: 16.2,
                    padding: const EdgeInsets.fromLTRB(4.5, 0, 5.4, 0),
                    decoration: BoxDecoration(
                      color: colors.textPrimary,
                      borderRadius: BorderRadius.circular(8.1),
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Container(
                          width: 4.5,
                          height: 4.5,
                          decoration: BoxDecoration(
                            color: colors.page,
                            shape: BoxShape.circle,
                          ),
                        ),
                        const SizedBox(width: 3.6),
                        Text(
                          _clock(v.now, v.offsetMinutes),
                          style: pdText(
                            colors.page,
                            size: 9,
                            weight: FontWeight.w600,
                            mono: true,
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
    );
  }
}

/// Lane borders, grid lines and the hatched future.
class _BackPainter extends CustomPainter {
  _BackPainter({
    required this.lanes,
    required this.grid,
    required this.future,
    required this.border,
    required this.strong,
  });

  /// Each lane's top and track height.
  final List<(double, double)> lanes;
  final List<(double, bool)> grid;

  /// Where the future begins, in px; null when the window is all past.
  final double? future;
  final Color border;
  final Color strong;

  @override
  void paint(Canvas canvas, Size size) {
    final line = Paint()..color = border;
    for (final (top, height) in lanes) {
      canvas.drawRect(Rect.fromLTWH(0, top, size.width, 1), line);
      final trackTop = top + 1 + 5.4 + _labelLine + 1.8;
      for (final (x, isDay) in grid) {
        canvas.drawRect(
          isDay
              ? Rect.fromLTWH(x - 1, trackTop, 2, height)
              : Rect.fromLTWH(x, trackTop, 1, height),
          isDay ? (Paint()..color = strong) : line,
        );
      }
    }
    final from = future;
    if (from != null && from < size.width) {
      final rect = Rect.fromLTRB(math.max(from, 0), 0, size.width, size.height);
      hatch(canvas, rect, border.withValues(alpha: border.a * .8), 5.4, .9);
    }
  }

  @override
  bool shouldRepaint(_BackPainter old) => true;
}

/// Stripes at -55°, as `repeating-linear-gradient(-55deg, transparent 0 gap,
/// color gap gap+stripe)`.
void hatch(Canvas canvas, Rect rect, Color color, double gap, double stripe) {
  canvas.save();
  canvas.clipRect(rect);
  final period = gap + stripe;
  // The gradient runs up and to the left; stripes lie across it.
  const angle = -55 * math.pi / 180;
  final normal = Offset(math.sin(angle), -math.cos(angle));
  final along = Offset(-normal.dy, normal.dx);
  final paint = Paint()
    ..color = color
    ..strokeWidth = stripe;
  final corners = [
    rect.topLeft,
    rect.topRight,
    rect.bottomLeft,
    rect.bottomRight,
  ];
  double project(Offset point, Offset axis) =>
      point.dx * axis.dx + point.dy * axis.dy;
  final across = corners.map((p) => project(p, normal));
  final low = across.reduce(math.min);
  final high = across.reduce(math.max);
  final lengthwise = corners.map((p) => project(p, along));
  final start = along * lengthwise.reduce(math.min);
  final end = along * lengthwise.reduce(math.max);
  for (var d = (low / period).floor() * period; d <= high; d += period) {
    final center = normal * (d + gap + stripe / 2);
    canvas.drawLine(center + start, center + end, paint);
  }
  canvas.restore();
}

/// A run's bar: the kind's gradient, a glow while live, an outline once stopped.
class _Bar extends StatelessWidget {
  const _Bar({
    required this.kind,
    required this.outcome,
    required this.cut,
    required this.sheen,
    required this.children,
  });
  final Color kind;
  final Outcome outcome;
  final bool cut;
  final Animation<double>? sheen;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final radius = cut
        ? const BorderRadius.horizontal(right: Radius.circular(4.5))
        : BorderRadius.circular(4.5);
    final live = outcome == Outcome.live;
    final ink = outcome == Outcome.failed ? colors.danger : kind;
    final shadows = switch (outcome) {
      Outcome.stopped => const <BoxShadow>[],
      Outcome.live => [
        BoxShadow(color: ink.withValues(alpha: .35), spreadRadius: 1),
        BoxShadow(
          color: ink.withValues(alpha: .55),
          offset: const Offset(0, 1.8),
          blurRadius: 12.6,
        ),
      ],
      _ => const [
        BoxShadow(
          color: Color(0x33000000),
          offset: Offset(0, 1),
          blurRadius: 2,
        ),
      ],
    };
    return DecoratedBox(
      decoration: BoxDecoration(borderRadius: radius, boxShadow: shadows),
      child: ClipRRect(
        borderRadius: radius,
        child: CustomPaint(
          painter: _BarPainter(
            kind: ink,
            outcome: outcome,
            cut: cut,
            content: colors.content,
            canvas: colors.page,
            sheen: sheen,
          ),
          // A bar narrower than its face clips it, as the web's overflow: hidden.
          child: ConstraintsTransformBox(
            alignment: Alignment.centerLeft,
            clipBehavior: Clip.hardEdge,
            constraintsTransform: (constraints) => constraints.copyWith(
              minWidth: 0,
              maxWidth: math.max(constraints.maxWidth, 48),
            ),
            child: Padding(
              padding: const EdgeInsets.fromLTRB(4.5, 0, 5.4, 0),
              child: Row(
                children: [
                  for (final (index, child) in children.indexed) ...[
                    if (index > 0) const SizedBox(width: 3.6),
                    child,
                  ],
                  if (live) const SizedBox(width: 1.8),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _BarPainter extends CustomPainter {
  _BarPainter({
    required this.kind,
    required this.outcome,
    required this.cut,
    required this.content,
    required this.canvas,
    required this.sheen,
  }) : super(repaint: outcome == Outcome.live ? sheen : null);

  final Color kind;
  final Outcome outcome;
  final bool cut;
  final Color content;
  final Color canvas;
  final Animation<double>? sheen;

  @override
  void paint(Canvas canvas, Size size) {
    final rect = Offset.zero & size;
    if (outcome == Outcome.stopped) {
      hatch(canvas, rect, kind.withValues(alpha: .18), 4.5, .9);
      canvas.drawRect(
        rect.deflate(.5),
        Paint()
          ..style = PaintingStyle.stroke
          ..color = kind.withValues(alpha: .55),
      );
      canvas.drawRect(
        Rect.fromLTWH(0, 0, 2.7, size.height),
        Paint()..color = kind,
      );
    } else {
      final (top, bottom) = outcome == Outcome.failed
          ? (Color.lerp(content, kind, .70)!, Color.lerp(content, kind, .55)!)
          : (
              Color.lerp(Colors.white, kind, .88)!,
              Color.lerp(Colors.black, kind, .86)!,
            );
      canvas.drawRect(
        rect,
        Paint()
          ..shader = LinearGradient(
            begin: Alignment.topCenter,
            end: Alignment.bottomCenter,
            colors: [top, bottom],
          ).createShader(rect),
      );
      final live = outcome == Outcome.live;
      // Inset highlights: a light top edge and, unless live, a dark bottom one.
      canvas.drawRect(
        Rect.fromLTWH(0, 0, size.width, 1),
        Paint()..color = Colors.white.withValues(alpha: live ? .32 : .28),
      );
      if (!live) {
        canvas.drawRect(
          Rect.fromLTWH(0, size.height - 1, size.width, 1),
          Paint()..color = Colors.black.withValues(alpha: .18),
        );
      }
      if (live) {
        final phase = sheen?.value ?? .55;
        // The sheen sweeps across in the first 55 % of each cycle.
        final t = math.min(phase / .55, 1.0);
        final band = size.width * 2.5;
        final x =
            size.width * 2.5 * (1 - t) - band * .5 + size.width * (t - .5);
        final sweep = Rect.fromLTWH(x - band / 2, 0, band, size.height);
        canvas.drawRect(
          rect,
          Paint()
            ..shader = LinearGradient(
              begin: const Alignment(-1, -.2),
              end: const Alignment(1, .2),
              colors: const [
                Color(0x00FFFFFF),
                Color(0x47FFFFFF),
                Color(0x00FFFFFF),
              ],
              stops: const [.25, .5, .75],
            ).createShader(sweep),
        );
        // The growing edge: a white line with a glow.
        final edge = Rect.fromLTWH(size.width - 1.8, 0, 1.8, size.height);
        canvas.drawRect(
          edge.inflate(1.8),
          Paint()
            ..color = Colors.white.withValues(alpha: .6)
            ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 3.6),
        );
        canvas.drawRect(
          edge,
          Paint()..color = Colors.white.withValues(alpha: .9),
        );
      }
    }
    if (cut) {
      final fade = Rect.fromLTWH(0, 0, 9, size.height);
      canvas.drawRect(
        fade,
        Paint()
          ..shader = LinearGradient(
            colors: [
              this.canvas.withValues(alpha: .5),
              this.canvas.withValues(alpha: 0),
            ],
          ).createShader(fade),
      );
    }
  }

  @override
  bool shouldRepaint(_BarPainter old) =>
      old.kind != kind ||
      old.outcome != outcome ||
      old.cut != cut ||
      old.content != content ||
      old.canvas != canvas;
}

/// A scheduled run's dashed label, its marker on the side it points from.
class _GhostLabel extends StatelessWidget {
  const _GhostLabel({required this.text, required this.flip, this.face});
  final String text;
  final bool flip;
  final Widget? face;
  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Semantics(
      button: true,
      label: text,
      excludeSemantics: true,
      child: CustomPaint(
        foregroundPainter: _GhostPainter(
          dash: colors.strongBorder,
          marker: colors.textSecondary,
          flip: flip,
        ),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(4.5 + 1, 1, 6.3 + 1, 1),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              if (face != null) ...[face!, const SizedBox(width: 3.6)],
              Flexible(
                child: Text(
                  text,
                  maxLines: 1,
                  softWrap: false,
                  overflow: TextOverflow.ellipsis,
                  style: pdText(colors.textSecondary, size: 9.9),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _GhostPainter extends CustomPainter {
  _GhostPainter({required this.dash, required this.marker, required this.flip});
  final Color dash;
  final Color marker;
  final bool flip;

  @override
  void paint(Canvas canvas, Size size) {
    DashedOutline(color: dash, radius: 4.5).paint(canvas, size);
    // The marker reaches a little past the label, at the moment it is due.
    final x = flip ? size.width - 1.8 : 0.0;
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTWH(x, -1.7, 1.8, size.height + 3.4),
        const Radius.circular(1),
      ),
      Paint()..color = marker,
    );
  }

  @override
  bool shouldRepaint(_GhostPainter old) =>
      old.dash != dash || old.marker != marker || old.flip != flip;
}
