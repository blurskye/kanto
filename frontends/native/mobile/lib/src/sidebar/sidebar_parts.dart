/// The pieces of the phone drawer, after the design mock's phone sidebar and
/// the web drawer (`components/mobile/sidebar/phone.css`). The mock draws the
/// phone at 90 %, so its plain sizes appear here at 0.9x; rows, the switcher,
/// the search bar and the gutter stay whole.
library;

import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../bot_avatar.dart';
import '../color_tokens.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import 'sidebar_icons.dart';

/// Row height and the smallest touch target.
const double drawerRow = 44;

/// The drawer's side gutter.
const double drawerGutter = 16;

/// Plain row text.
const double drawerText = 15.3;

/// Space inside a row and between its icon and text.
const double drawerPad = 10.8;

/// The drawer's text: Inter at the mock's tight tracking.
TextStyle drawerStyle(
  Color color, {
  double size = drawerText,
  FontWeight weight = FontWeight.w400,
  double? height,
}) => TextStyle(
  color: color,
  fontSize: size,
  fontWeight: weight,
  height: height,
  letterSpacing: -.005 * size,
);

/// A press target with the drawer's quiet press colour and no splash or tap
/// focus ring. A hardware keyboard still shows where focus is.
class DrawerTap extends StatelessWidget {
  const DrawerTap({
    super.key,
    required this.child,
    required this.onTap,
    this.onLongPress,
    this.radius = 7.2,
    this.pressed,
    this.label,
    this.selected = false,
  });

  final Widget child;
  final VoidCallback? onTap;
  final VoidCallback? onLongPress;
  final double radius;

  /// The colour while pressed; the hover token by default.
  final Color? pressed;
  final String? label;
  final bool selected;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Semantics(
      button: true,
      selected: selected,
      label: label,
      excludeSemantics: label != null,
      child: InkWell(
        onTap: onTap,
        onLongPress: onLongPress,
        borderRadius: BorderRadius.circular(radius),
        splashFactory: NoSplash.splashFactory,
        mouseCursor: SystemMouseCursors.click,
        highlightColor: selected ? Colors.transparent : pressed ?? colors.hover,
        hoverColor: Colors.transparent,
        focusColor: colors.hover,
        child: child,
      ),
    );
  }
}

/// A nav row: an icon and a label, 44 tall. New chat is brighter; the list
/// actions (New bot, New project, Find a project) are muted.
class DrawerNavRow extends StatelessWidget {
  const DrawerNavRow({
    super.key,
    required this.glyph,
    required this.label,
    required this.onTap,
    this.strong = false,
    this.quiet = false,
    this.semanticLabel,
  });

  final SidebarGlyph glyph;
  final String label;
  final VoidCallback? onTap;
  final bool strong;
  final bool quiet;
  final String? semanticLabel;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final text = strong
        ? colors.textPrimary
        : quiet
        ? colors.textMuted
        : colors.textSecondary;
    final icon = strong ? colors.textSecondary : colors.textMuted;
    return DrawerTap(
      onTap: onTap,
      label: semanticLabel ?? label,
      child: SizedBox(
        height: drawerRow,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: drawerPad),
          child: Row(
            children: [
              SidebarIcon(glyph, color: icon),
              const SizedBox(width: drawerPad),
              Expanded(
                child: Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: drawerStyle(text),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// A chat row: its title, and a spinner while it runs. Hold it for its sheet.
class DrawerChatRow extends StatelessWidget {
  const DrawerChatRow({
    super.key,
    required this.title,
    required this.selected,
    required this.status,
    required this.onTap,
    required this.onLongPress,
    this.nested = false,
    this.needsOk = false,
  });

  final String title;
  final bool selected;
  final api.PhoneRowStatus status;
  final bool nested;
  final bool needsOk;
  final VoidCallback onTap;
  final VoidCallback onLongPress;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: const EdgeInsets.only(bottom: .9),
      child: Material(
        type: MaterialType.transparency,
        child: Ink(
          decoration: BoxDecoration(
            color: selected ? colors.selected : null,
            borderRadius: BorderRadius.circular(7.2),
          ),
          child: DrawerTap(
            onTap: onTap,
            onLongPress: onLongPress,
            selected: selected,
            label: title,
            child: SizedBox(
              height: drawerRow,
              child: Padding(
                padding: EdgeInsets.only(
                  left: nested ? 34.2 : drawerPad,
                  right: drawerPad,
                ),
                child: Row(
                  children: [
                    Expanded(
                      child: Text(
                        title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: drawerStyle(
                          selected ? colors.textPrimary : colors.textSecondary,
                          height: 19.8 / drawerText,
                        ),
                      ),
                    ),
                    if (needsOk) ...[
                      const SizedBox(width: 7.2),
                      Icon(Icons.circle_outlined, size: 10, color: colors.warning,
                          semanticLabel: 'Needs your OK'),
                    ] else if (status != api.PhoneRowStatus.idle) ...[
                      const SizedBox(width: 7.2),
                      DrawerStatusMark(status),
                    ],
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class DrawerStatusMark extends StatelessWidget {
  const DrawerStatusMark(this.status, {super.key});

  final api.PhoneRowStatus status;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final label = switch (status) {
      api.PhoneRowStatus.ask => 'Needs your OK',
      api.PhoneRowStatus.question => 'Needs an answer',
      api.PhoneRowStatus.limited => 'Usage limit',
      api.PhoneRowStatus.working => 'Working',
      api.PhoneRowStatus.failed => 'Failed',
      api.PhoneRowStatus.done => 'New',
      api.PhoneRowStatus.idle => '',
    };
    if (label.isEmpty) return const SizedBox.shrink();
    final dot = switch (status) {
      api.PhoneRowStatus.ask => colors.warning,
      api.PhoneRowStatus.failed => colors.danger,
      _ => colors.textPrimary,
    };
    return Tooltip(
      message: label,
      child: SizedBox.square(
        dimension: 14,
        child: Center(
          child: switch (status) {
            api.PhoneRowStatus.working => const RunningSpinner(),
            api.PhoneRowStatus.limited => Icon(Icons.schedule, size: 12, color: colors.textMuted),
            _ => DecoratedBox(
              decoration: BoxDecoration(
                color: status == api.PhoneRowStatus.question ? null : dot,
                borderRadius: BorderRadius.circular(status == api.PhoneRowStatus.failed ? 1.5 : 5),
                border: status == api.PhoneRowStatus.question
                    ? Border.all(color: Theme.of(context).colorScheme.tertiary, width: 1.2)
                    : null,
              ),
              child: SizedBox.square(dimension: status == api.PhoneRowStatus.failed ? 7 : 9),
            ),
          },
        ),
      ),
    );
  }
}

/// The 10px ring that turns while a chat runs.
class RunningSpinner extends StatefulWidget {
  const RunningSpinner({super.key});

  @override
  State<RunningSpinner> createState() => _RunningSpinnerState();
}

class _RunningSpinnerState extends State<RunningSpinner>
    with SingleTickerProviderStateMixin {
  late final AnimationController _turn = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 900),
  );

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (phoneReducedMotion(context)) {
      _turn.stop();
    } else if (!_turn.isAnimating) {
      _turn.repeat();
    }
  }

  @override
  void dispose() {
    _turn.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Semantics(
      label: 'Working',
      child: RotationTransition(
        turns: _turn,
        child: CustomPaint(
          size: const Size.square(10),
          painter: _RingPainter(colors.textMuted, colors.textPrimary),
        ),
      ),
    );
  }
}

class _RingPainter extends CustomPainter {
  _RingPainter(this.track, this.head);

  final Color track;
  final Color head;

  @override
  void paint(Canvas canvas, Size size) {
    const stroke = 1.5;
    final rect = (Offset.zero & size).deflate(stroke / 2);
    final paint = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = stroke
      ..color = track;
    canvas.drawOval(rect, paint);
    canvas.drawArc(
      rect,
      -math.pi * 3 / 4,
      math.pi / 2,
      false,
      paint..color = head,
    );
  }

  @override
  bool shouldRepaint(_RingPainter old) =>
      old.track != track || old.head != head;
}

/// A bot or group row: a face (or faces), the name, then the last words. Hold it for its sheet; a tap on it makes the faces
/// look at you.
class DrawerBotRow extends StatelessWidget {
  const DrawerBotRow({
    super.key,
    required this.face,
    required this.name,
    required this.time,
    required this.detail,
    required this.status,
    required this.selected,
    required this.onTap,
    required this.onLongPress,
  });

  final Widget face;
  final String name;
  final String time;
  final String detail;
  final api.PhoneRowStatus status;
  final bool selected;
  final VoidCallback onTap;
  final VoidCallback onLongPress;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: const EdgeInsets.only(bottom: 1.8),
      child: AvatarHost(
        child: Material(
          type: MaterialType.transparency,
          child: Ink(
            decoration: BoxDecoration(
              color: selected ? colors.selected : null,
              borderRadius: BorderRadius.circular(9),
            ),
            child: DrawerTap(
              onTap: onTap,
              onLongPress: onLongPress,
              radius: 9,
              selected: selected,
              label: 'Open $name',
              child: ConstrainedBox(
                constraints: const BoxConstraints(minHeight: 64),
                child: Padding(
                  padding: const EdgeInsets.only(left: 7.2, right: drawerPad),
                  child: Row(
                    children: [
                      face,
                      const SizedBox(width: drawerPad),
                      Expanded(
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Row(
                              crossAxisAlignment: CrossAxisAlignment.baseline,
                              textBaseline: TextBaseline.alphabetic,
                              children: [
                                Expanded(
                                  child: Text(
                                    name,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: drawerStyle(
                                      colors.textPrimary,
                                      weight: FontWeight.w500,
                                      height: 19.8 / drawerText,
                                    ),
                                  ),
                                ),
                                if (status != api.PhoneRowStatus.idle) ...[
                                  const SizedBox(width: 8),
                                  DrawerStatusMark(status),
                                ],
                                if (time.isNotEmpty) ...[
                                  const SizedBox(width: 8),
                                  Text(
                                    time,
                                    style:
                                        drawerStyle(
                                          colors.textMuted,
                                          size: 13,
                                        ).copyWith(
                                          fontFeatures: const [
                                            FontFeature.tabularFigures(),
                                          ],
                                        ),
                                  ),
                                ],
                              ],
                            ),
                            const SizedBox(height: 2.7),
                            Text(
                              detail,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: drawerStyle(
                                colors.textSecondary,
                                size: 13.5,
                                height: 18 / 13.5,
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
          ),
        ),
      ),
    );
  }
}

/// Bots | Projects | Chats: a filled track with a raised tab that slides.
class DrawerSegments extends StatelessWidget {
  const DrawerSegments({
    super.key,
    required this.labels,
    required this.index,
    required this.onSelect,
  });

  final List<String> labels;
  final int index;
  final ValueChanged<int> onSelect;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final dark = Theme.of(context).brightness == Brightness.dark;
    final track = dark
        ? Color.lerp(colors.navigationCanvas, colors.textPrimary, .05)!
        : colors.selected;
    final active = dark
        ? Color.lerp(colors.navigationCanvas, colors.textPrimary, .12)!
        : colors.canvas;
    final slide = phoneReducedMotion(context)
        ? Duration.zero
        : const Duration(milliseconds: 340);
    return Container(
      height: 46,
      margin: const EdgeInsets.fromLTRB(drawerGutter, 3.6, drawerGutter, 10.8),
      padding: const EdgeInsets.all(2.7),
      decoration: BoxDecoration(
        color: track,
        borderRadius: BorderRadius.circular(9),
      ),
      child: LayoutBuilder(
        builder: (context, constraints) {
          final width = constraints.maxWidth / labels.length;
          return Stack(
            children: [
              AnimatedPositioned(
                duration: slide,
                curve: phoneEaseOut,
                left: index * width,
                top: 0,
                bottom: 0,
                width: width,
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    color: active,
                    borderRadius: BorderRadius.circular(7.2),
                    boxShadow: const [
                      BoxShadow(
                        color: Color(0x33000000),
                        offset: Offset(0, .9),
                        blurRadius: 1.8,
                      ),
                    ],
                  ),
                ),
              ),
              Row(
                children: [
                  for (var i = 0; i < labels.length; i++)
                    Expanded(
                      child: Semantics(
                        selected: i == index,
                        button: true,
                        label: labels[i],
                        excludeSemantics: true,
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onTap: () => onSelect(i),
                          child: Center(
                            child: AnimatedDefaultTextStyle(
                              duration: const Duration(milliseconds: 220),
                              style: DefaultTextStyle.of(context).style.merge(
                                drawerStyle(
                                  i == index
                                      ? colors.textPrimary
                                      : colors.textSecondary,
                                  size: 14.4,
                                  weight: FontWeight.w500,
                                ),
                              ),
                              child: Text(labels[i], maxLines: 1),
                            ),
                          ),
                        ),
                      ),
                    ),
                ],
              ),
            ],
          );
        },
      ),
    );
  }
}

/// The three lists side by side; the active one slides in with the tab. All
/// stay mounted so each keeps its scroll.
class DrawerTrack extends StatelessWidget {
  const DrawerTrack({super.key, required this.index, required this.children});

  final int index;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final slide = phoneReducedMotion(context)
        ? Duration.zero
        : const Duration(milliseconds: 340);
    return ClipRect(
      child: LayoutBuilder(
        builder: (context, constraints) {
          final width = constraints.maxWidth;
          return TweenAnimationBuilder<double>(
            tween: Tween(end: index.toDouble()),
            duration: slide,
            curve: phoneEaseOut,
            builder: (context, at, _) => Stack(
              children: [
                for (var i = 0; i < children.length; i++)
                  Positioned(
                    left: (i - at) * width,
                    width: width,
                    top: 0,
                    bottom: 0,
                    child: Offstage(
                      offstage: (i - at).abs() >= 1,
                      child: TickerMode(
                        enabled: (i - at).abs() < 1,
                        child: IgnorePointer(
                          ignoring: i != index,
                          child: ExcludeSemantics(
                            excluding: i != index,
                            child: ExcludeFocus(
                              excluding: i != index,
                              child: children[i],
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          );
        },
      ),
    );
  }
}

/// The drawer's footer, one row: the machine, then Dashboard with how many
/// things need you, then Settings.
class DrawerFooter extends StatelessWidget {
  const DrawerFooter({
    super.key,
    required this.machine,
    required this.needs,
    required this.onMachine,
    required this.onDashboard,
    required this.onSettings,
  });

  final String machine;

  /// How many things need the person; the count shows only above zero.
  final int needs;
  final VoidCallback onMachine;
  final VoidCallback onDashboard;
  final VoidCallback onSettings;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: EdgeInsets.fromLTRB(
        drawerGutter,
        7.2,
        drawerGutter,
        7.2 + MediaQuery.paddingOf(context).bottom,
      ),
      child: Row(
        children: [
          Expanded(
            child: DrawerTap(
              onTap: onMachine,
              label: 'Machine: $machine',
              child: SizedBox(
                height: drawerRow,
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: drawerPad),
                  child: Row(
                    children: [
                      SidebarIcon(
                        machine == 'desync'
                            ? SidebarGlyph.laptop
                            : SidebarGlyph.monitor,
                        color: colors.textMuted,
                      ),
                      const SizedBox(width: drawerPad),
                      Expanded(
                        child: Text(
                          machine,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: drawerStyle(colors.textSecondary),
                        ),
                      ),
                      const SizedBox(width: drawerPad),
                      SidebarIcon(
                        SidebarGlyph.updown,
                        size: 16.2,
                        color: colors.textMuted,
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(width: 1.8),
          _Tool(
            glyph: SidebarGlyph.dashboard,
            label: needs > 0 ? 'Dashboard, $needs need you' : 'Dashboard',
            onTap: onDashboard,
            badge: needs > 0 ? NeedsCount(needs) : null,
          ),
          const SizedBox(width: 1.8),
          _Tool(
            glyph: SidebarGlyph.settings,
            label: 'Settings',
            onTap: onSettings,
          ),
        ],
      ),
    );
  }
}

class _Tool extends StatelessWidget {
  const _Tool({
    required this.glyph,
    required this.label,
    required this.onTap,
    this.badge,
  });

  final SidebarGlyph glyph;
  final String label;
  final VoidCallback onTap;
  final Widget? badge;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return SizedBox.square(
      dimension: drawerRow,
      child: DrawerTap(
        onTap: onTap,
        label: label,
        child: Stack(
          clipBehavior: Clip.none,
          children: [
            Center(child: SidebarIcon(glyph, color: colors.textMuted)),
            if (badge != null) Positioned(top: 2.7, right: .9, child: badge!),
          ],
        ),
      ),
    );
  }
}

/// How many things need you, on the Dashboard button.
class NeedsCount extends StatelessWidget {
  const NeedsCount(this.count, {super.key});

  final int count;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final ground = colors.navigationCanvas;
    return Container(
      constraints: const BoxConstraints(minWidth: 17.1),
      height: 17.1,
      padding: const EdgeInsets.symmetric(horizontal: 4.5),
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: Color.lerp(ground, colors.textPrimary, .16),
        borderRadius: BorderRadius.circular(9),
        boxShadow: [BoxShadow(color: ground, spreadRadius: 1.8)],
      ),
      child: Text(
        '$count',
        style: TextStyle(
          color: colors.textPrimary,
          fontSize: 10.35,
          fontWeight: FontWeight.w600,
          height: 1,
          fontFeatures: const [FontFeature.tabularFigures()],
        ),
      ),
    );
  }
}
