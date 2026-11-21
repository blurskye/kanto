import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart' show OverflowBoxFit;
import 'package:flutter/services.dart';
import 'package:url_launcher/url_launcher.dart';

import '../color_tokens.dart';
import '../dashboard/dashboard_style.dart' show monoFamily;
import '../icons.dart';
import '../phone_motion.dart';
import '../rust/api.dart';
import '../settings/agent_avatar.dart';
import '../settings/phone_preferences.dart';
import 'diff_view.dart';

// mock-crisp workspace.svelte.ts::zoom: phone Appearance 100% draws at 90%.
const _phoneToolZoom = .9;

/// A foldable group of consecutive tool calls.
class ToolGroupHeader extends StatelessWidget {
  const ToolGroupHeader({
    super.key,
    required this.summary,
    required this.failed,
    required this.expanded,
    required this.onTap,
  });

  final String summary;
  final int failed;
  final bool expanded;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final text = summary.replaceFirst(RegExp(r'\s*·\s*\d+ failed$'), '');
    return Semantics(
      expanded: expanded,
      child: _ToolButton(
        key: ValueKey('tool-group-$summary'),
        onTap: onTap,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 44),
          child: Row(
            children: [
              DefaultTextStyle.merge(
                style: TextStyle(color: colors.textMuted),
                child: const WebIcon.checks(size: 15 * _phoneToolZoom),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  text,
                  style: TextStyle(
                    color: colors.textSecondary,
                    fontSize: 12 * _phoneToolZoom,
                    letterSpacing: -.005 * 12 * _phoneToolZoom,
                    height: 1.6,
                  ),
                ),
              ),
              if (failed > 0) ...[
                const SizedBox(width: 8),
                Text(
                  '$failed failed',
                  style: TextStyle(
                    color: colors.danger,
                    fontSize: 11 * _phoneToolZoom,
                  ),
                ),
              ],
              const SizedBox(width: 8),
              DefaultTextStyle.merge(
                style: TextStyle(color: colors.textMuted),
                child: expanded
                    ? const WebIcon.chevronDown(size: 12)
                    : const WebIcon.chevronRight(size: 12),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// A tool's real status and captured output. File operations use a code card;
/// other tools stay compact. Expanding always shows the entire output.
class ToolLine extends StatefulWidget {
  const ToolLine({
    super.key,
    required this.title,
    required this.target,
    required this.state,
    required this.details,
    required this.durationMs,
    required this.shown,
    required this.onTap,
    this.files = const [],
    this.minimal = false,
    this.loadWorkers,
    this.onOpenWorker,
    this.onBotAsk,
    this.loadAgents,
  });

  final List<DiffFile> files;
  final String title;
  final String? target;
  final ToolState state;
  final String details;
  final BigInt? durationMs;
  final bool shown;
  final bool minimal;
  final VoidCallback onTap;
  final Future<List<PhoneWorker>> Function()? loadWorkers;
  final ValueChanged<PhoneWorker>? onOpenWorker;
  final ValueChanged<String>? onBotAsk;
  final Future<List<AgentRow>> Function()? loadAgents;

  @override
  State<ToolLine> createState() => _ToolLineState();
}

class _ToolLineState extends State<ToolLine> {
  bool _full = false;
  bool _rawOpen = false;
  PhoneWorker? _worker;
  String _workerPicture = '';

  @override
  void initState() {
    super.initState();
    unawaited(_loadWorker());
  }

  @override
  void didUpdateWidget(ToolLine oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.details != widget.details) unawaited(_loadWorker());
  }

  Future<void> _loadWorker() async {
    if (!_isStartCall(_presentation(widget.details))) return;
    final details = widget.details;
    _worker = null;
    _workerPicture = '';
    try {
      final result =
          jsonDecode(details.split('\n\nRaw presentation:\n').first) as Map;
      final run = result['run_id'];
      if (run is! String || widget.loadWorkers == null) return;
      final workers = await widget.loadWorkers!();
      if (!mounted || details != widget.details) return;
      final worker = workers.where((worker) => worker.runId == run).firstOrNull;
      setState(() => _worker = worker);
      if (worker == null || widget.loadAgents == null) return;
      final agents = await widget.loadAgents!();
      if (!mounted || details != widget.details) return;
      setState(() => _workerPicture =
          agents.where((agent) => agent.name == worker.name).firstOrNull?.icon ?? '');
    } on FormatException {
      // Historical calls without a recorded run remain plain rows.
    } catch (_) {
      // A worker lookup must not put a reconnect or raw error in the transcript.
    }
  }

  Future<void> _actions() async {
    final copyAllowed =
        PhonePreferencesScope.maybeOf(context)?.value?.clipboardCopy ?? true;
    await showPhoneSheet<void>(
      context: context,
      milliseconds: 0,
      reverseMilliseconds: 0,
      backgroundColor: KantoColors.of(context).content,
      builder: (sheetContext) => SafeArea(
        top: false,
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Padding(
                padding: const EdgeInsets.only(left: 4, bottom: 16),
                child: Row(
                  children: [
                    const Expanded(
                      child: Text(
                        'Code actions',
                        style: TextStyle(
                          fontSize: 15,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                    IconButton(
                      tooltip: 'Close',
                      onPressed: () => Navigator.pop(sheetContext),
                      icon: const WebIcon.close(size: 14),
                    ),
                  ],
                ),
              ),
              if (widget.files.any(
                (file) => file.lines.any((line) => line.kind == 'context'),
              ))
                ListTile(
                  title: Text(_full ? 'Changes only' : 'Full file'),
                  onTap: () {
                    setState(() => _full = !_full);
                    Navigator.pop(sheetContext);
                  },
                ),
              if (copyAllowed && widget.files.isNotEmpty)
                ListTile(
                  title: const Text('Copy code'),
                  onTap: () {
                    Clipboard.setData(
                      ClipboardData(
                        text: widget.files
                            .map(
                              (file) => file.lines
                                  .where((line) => line.kind != 'remove')
                                  .map((line) => line.text)
                                  .join('\n'),
                            )
                            .join('\n'),
                      ),
                    );
                    Navigator.pop(sheetContext);
                  },
                ),
              if (widget.details.isNotEmpty)
                ListTile(
                  title: const Text('Details'),
                  onTap: () {
                    Navigator.pop(sheetContext);
                    showPhoneDialog<void>(
                      context: context,
                      builder: (context) => AlertDialog(
                        title: const Text('Details'),
                        content: SingleChildScrollView(
                          child: SelectableText(widget.details),
                        ),
                        actions: [
                          TextButton(
                            onPressed: () => Navigator.pop(context),
                            child: const Text('Close'),
                          ),
                        ],
                      ),
                    );
                  },
                ),
            ],
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final title = widget.title;
    final target = widget.target;
    final state = widget.state;
    final details = widget.details;
    final files = widget.files;
    final shown = widget.shown;
    final onTap = widget.onTap;
    final colors = KantoColors.of(context);
    final failed = _failed(state);
    final codeCard = shown && files.isNotEmpty;
    final presentation = _presentation(details);
    Widget? answeredAsk;
    final asks = presentation?['bot_asks'];
    if (asks is List && asks.isNotEmpty && asks.last is Map) {
      final ask = asks.last as Map;
      final answer = ask['answer'];
      final pending = answer == null;
      final id = ask['id'];
      final open = pending && id is String && widget.onBotAsk != null
          ? () => widget.onBotAsk!(id)
          : null;
      final lead = switch (answer) {
        null => 'Waiting for your OK',
        'allowed' => 'You allowed',
        'denied_by_you' => 'You denied',
        _ => 'Not answered, the run stopped',
      };
      final style = TextStyle(color: colors.textSecondary, fontSize: 12);
      final askRow = Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _ToolButton(
            onTap: open,
            child: ConstrainedBox(
              constraints: const BoxConstraints(minHeight: 44),
              child: Row(
                children: [
                  Icon(
                    pending ? Icons.timelapse : answer == 'allowed'
                        ? Icons.check : Icons.close,
                    size: 13,
                    color: pending ? colors.warning : colors.textMuted,
                  ),
                  const SizedBox(width: 7),
                  Flexible(child: Text(lead, style: style)),
                  if ((ask['command'] ?? ask['action']) case final String command)
                    Expanded(
                      child: Padding(
                        padding: const EdgeInsets.only(left: 6),
                        child: Text(
                          command,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: style,
                        ),
                      ),
                    ),
                  if (open != null) const WebIcon.chevronRight(size: 12),
                ],
              ),
            ),
          ),
          if (ask['call_id'] != null && answer == 'denied_by_you')
            Text('Denied by you', style: style),
        ],
      );
      if (answer != 'allowed' || ask['call_id'] == null) return askRow;
      answeredAsk = askRow;
    }
    final refusal = presentation?['project_details']?['refusal'];
    if (refusal is Map && refusal['type'] == 'reviewer') {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: Text.rich(
          TextSpan(
            style: TextStyle(color: colors.textMuted, fontSize: 12),
            children: [
              const TextSpan(text: 'Reviewer blocked '),
              TextSpan(
                text: target ?? '',
                style: const TextStyle(fontFamily: 'monospace'),
              ),
              TextSpan(text: " — ${refusal['reason']}"),
            ],
          ),
        ),
      );
    }
    final sources = (presentation?['sources']?['links'] as List? ?? [])
        .cast<Map>();
    final search = presentation?['kind'] == 'search';
    final spawned = _isStartCall(presentation);
    final worker = _worker;
    final background = presentation?['arguments']?['background'];
    final tag = background == true
        ? 'background'
        : background == false
        ? 'waits'
        : null;
    final arguments = presentation?['arguments'];
    final agent =
        worker?.name ?? (spawned ? arguments['agent_id'] as String : '');
    final task =
        worker?.assignment ?? (spawned ? arguments['task'] as String : '');
    final firstTask =
        task
            .split('\n')
            .map((line) => line.trim())
            .where((line) => line.isNotEmpty)
            .firstOrNull ??
        '';
    final recordedTask = RegExp(r'^<\d+ bytes>$').hasMatch(firstTask)
        ? ''
        : firstTask;
    final label = spawned
        ? 'Spawned agent · $agent${recordedTask.isEmpty ? '' : ' · $recordedTask'}'
        : [title, if (target?.isNotEmpty ?? false) target!].join(' ');
    final openWorker =
        spawned && !failed && worker != null && widget.onOpenWorker != null
        ? () => widget.onOpenWorker!(worker)
        : null;
    final tint = failed ? colors.danger : colors.textMuted;
    final row = Container(
      margin: const EdgeInsets.symmetric(vertical: 5 * _phoneToolZoom),
      clipBehavior: codeCard ? Clip.antiAlias : Clip.none,
      decoration: BoxDecoration(
        color: codeCard ? colors.panel : Colors.transparent,
        border: codeCard ? Border.all(color: colors.border) : null,
        borderRadius: BorderRadius.circular(11),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Semantics(
            expanded: spawned ? null : shown,
            child: _ToolButton(
              onTap: spawned ? openWorker : onTap,
              child: ConstrainedBox(
                constraints: const BoxConstraints(minHeight: 44),
                child: Padding(
                  padding: EdgeInsets.symmetric(
                    horizontal: (codeCard ? 12 : 4) * _phoneToolZoom,
                    vertical: 6 * _phoneToolZoom,
                  ),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      DefaultTextStyle.merge(
                        style: TextStyle(color: tint),
                        child: spawned
                            ? AgentFace(
                                name: agent, picture: _workerPicture,
                                size: 15 * _phoneToolZoom,
                                done: worker != null && !worker.active,
                              )
                            : _kindIcon(presentation?['kind'] as String?),
                      ),
                      const SizedBox(width: 8 * _phoneToolZoom),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              label,
                              maxLines: widget.minimal ? 1 : null,
                              overflow: widget.minimal
                                  ? TextOverflow.ellipsis
                                  : TextOverflow.clip,
                              style: const TextStyle(
                                fontSize: 12 * _phoneToolZoom,
                                height: 1.6,
                                fontWeight: FontWeight.w400,
                                letterSpacing: -.005 * 12 * _phoneToolZoom,
                              ),
                            ),
                            if (spawned && !widget.minimal && tag != null)
                              Container(
                                margin: const EdgeInsets.only(
                                  left: 8 * _phoneToolZoom,
                                ),
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 7 * _phoneToolZoom,
                                ),
                                decoration: BoxDecoration(
                                  border: Border.all(color: colors.border),
                                  borderRadius: BorderRadius.circular(999),
                                ),
                                child: Text(
                                  tag,
                                  style: TextStyle(
                                    color: colors.textMuted,
                                    fontSize: 11 * _phoneToolZoom,
                                    height: 17 / 11,
                                  ),
                                ),
                              ),
                          ],
                        ),
                      ),
                      if (!widget.minimal || failed) ...[
                        SizedBox(width: 8 * (spawned ? _phoneToolZoom : 1)),
                        Text(
                          _statusLabel(state),
                          style: TextStyle(
                            color: tint,
                            fontSize: 11 * _phoneToolZoom,
                            fontWeight: spawned ? FontWeight.w400 : null,
                            letterSpacing: spawned
                                ? -.005 * 11 * _phoneToolZoom
                                : null,
                          ),
                        ),
                      ],
                      if (!widget.minimal && !spawned) ...[
                        const SizedBox(width: 8),
                        DefaultTextStyle.merge(
                          style: TextStyle(color: tint),
                          child: shown
                              ? const WebIcon.chevronDown(size: 12)
                              : const WebIcon.chevronRight(size: 12),
                        ),
                      ],
                      if (openWorker != null) ...[
                        const SizedBox(width: 8 * _phoneToolZoom),
                        const WebIcon.sidebarRight(size: 13 * _phoneToolZoom),
                      ],
                      if (codeCard && shown)
                        IconButton(
                          tooltip: 'Code actions',
                          onPressed: _actions,
                          icon: Icon(
                            Icons.more_horiz,
                            size: 20,
                            color: colors.textPrimary,
                          ),
                        ),
                    ],
                  ),
                ),
              ),
            ),
          ),
          if (shown && !spawned)
            Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (search && sources.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.only(left: 28 * _phoneToolZoom),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        for (final source in sources)
                          _ReturnedSource(source: source),
                      ],
                    ),
                  ),
                if (search)
                  _ToolButton(
                    onTap: () => setState(() => _rawOpen = !_rawOpen),
                    child: ConstrainedBox(
                      constraints: const BoxConstraints(
                        minHeight: 44 * _phoneToolZoom,
                      ),
                      child: Row(
                        children: [
                          Icon(
                            _rawOpen
                                ? Icons.arrow_drop_down
                                : Icons.arrow_right,
                            size: 10 * _phoneToolZoom,
                            color: colors.textMuted,
                          ),
                          Text(
                            'Raw output',
                            style: TextStyle(
                              color: colors.textMuted,
                              fontSize: 12 * _phoneToolZoom,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                if (files.isNotEmpty) ...[
                  Divider(height: 1, color: colors.border),
                  for (final file in files)
                    DiffView(
                      file: file,
                      full: _full,
                      showPath: files.length > 1,
                    ),
                ] else if (details.isNotEmpty && (!search || _rawOpen)) ...[
                  if (codeCard) Divider(height: 1, color: colors.border),
                  Padding(
                    padding: const EdgeInsets.all(12),
                    child: SingleChildScrollView(
                      scrollDirection: Axis.horizontal,
                      child: SelectableText(
                        details,
                        style: TextStyle(
                          fontFamily: monoFamily,
                          fontSize: 12,
                          height: 1.75,
                          color: failed ? colors.danger : colors.textSecondary,
                        ),
                      ),
                    ),
                  ),
                ],
              ],
            ),
        ],
      ),
    );
    if (answeredAsk != null) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [answeredAsk, row],
      );
    }
    if (!spawned) return row;
    // phone.css's 28px reading-column gutter is inside the mock's 0.9 zoom.
    // The transcript list already reserves 28 physical pixels; give just the
    // work row the missing width, without changing neighbouring widgets.
    return LayoutBuilder(
      builder: (context, constraints) => OverflowBox(
        fit: OverflowBoxFit.deferToChild,
        minWidth: constraints.maxWidth + 28 * (1 - _phoneToolZoom),
        maxWidth: constraints.maxWidth + 28 * (1 - _phoneToolZoom),
        child: row,
      ),
    );
  }
}

bool _isStartCall(Map<String, dynamic>? presentation) {
  final arguments = presentation?['arguments'];
  return presentation?['kind'] == 'delegate' &&
      arguments is Map &&
      arguments['agent_id'] is String &&
      arguments['task'] is String;
}

bool _failed(ToolState state) =>
    state == ToolState.failed ||
    state == ToolState.interrupted ||
    state == ToolState.cancelled ||
    state == ToolState.unknown;

String _statusLabel(ToolState state) => switch (state) {
  ToolState.running => 'Running',
  ToolState.succeeded => 'Done',
  ToolState.failed => 'Failed',
  ToolState.interrupted => 'Interrupted',
  ToolState.cancelled => 'Cancelled',
  ToolState.unknown => 'Unknown',
};

Widget _kindIcon(String? kind) {
  if (kind == 'edit' || kind == 'write') {
    return const WebIcon.toolEdit(size: 14 * _phoneToolZoom);
  }
  if (kind == 'command') {
    return const WebIcon.toolCommand(size: 14 * _phoneToolZoom);
  }
  if (kind == 'search') {
    return const WebIcon.toolSearch(size: 14 * _phoneToolZoom);
  }
  return const WebIcon.toolRead(size: 14 * _phoneToolZoom);
}

// The bridge includes the complete captured presentation in the details field.
Map<String, dynamic>? _presentation(String details) {
  const marker = 'Raw presentation:\n';
  final start = details.lastIndexOf(marker);
  if (start < 0) return null;
  final raw = details
      .substring(start + marker.length)
      .split('\n\nArguments:\n')
      .first;
  try {
    return jsonDecode(raw) as Map<String, dynamic>;
  } on FormatException {
    return null;
  }
}

/// The mock's tool-head hover, pointer and 120ms ease colour transition.
/// There is no separate :active rule or disclosure transition in ToolMessage/ToolRun.
class _ToolButton extends StatefulWidget {
  const _ToolButton({super.key, required this.onTap, required this.child});
  final VoidCallback? onTap;
  final Widget child;
  @override
  State<_ToolButton> createState() => _ToolButtonState();
}

class _ToolButtonState extends State<_ToolButton> {
  bool _hovered = false;
  bool _focused = false;
  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return AnimatedContainer(
      duration: phoneMotionDuration(context, 120),
      curve: Curves.ease,
      decoration: BoxDecoration(
        color: widget.onTap != null && (_hovered || _focused)
            ? colors.hover
            : Colors.transparent,
        borderRadius: BorderRadius.circular(6),
      ),
      child: InkWell(
        mouseCursor: widget.onTap == null
            ? SystemMouseCursors.basic
            : SystemMouseCursors.click,
        borderRadius: BorderRadius.circular(6),
        hoverColor: Colors.transparent,
        highlightColor: Colors.transparent,
        splashFactory: NoSplash.splashFactory,
        onHover: (value) => setState(() => _hovered = value),
        onFocusChange: (value) => setState(() => _focused = value),
        onTap: widget.onTap,
        child: AnimatedDefaultTextStyle(
          duration: phoneMotionDuration(context, 120),
          curve: Curves.ease,
          style: DefaultTextStyle.of(context).style.copyWith(
            color: _hovered || _focused
                ? colors.textPrimary
                : colors.textSecondary,
          ),
          child: widget.child,
        ),
      ),
    );
  }
}

/// The mock rejects credentials, ambiguous authority and non-web schemes.
Uri? safeSourceUrl(String value) {
  if (RegExp(r'[\s\\\x00-\x1f]').hasMatch(value)) return null;
  final uri = Uri.tryParse(value);
  if (uri == null ||
      !['http', 'https'].contains(uri.scheme) ||
      uri.host.isEmpty ||
      uri.userInfo.isNotEmpty) {
    return null;
  }
  try {
    if (uri.port > 65535) return null;
  } on FormatException {
    return null;
  }
  return uri;
}

class _ReturnedSource extends StatelessWidget {
  const _ReturnedSource({required this.source});
  final Map source;
  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final url = source['url'] as String;
    final uri = safeSourceUrl(url);
    final style = TextStyle(
      color: colors.textSecondary,
      fontSize: 13 * _phoneToolZoom,
      letterSpacing: -.005 * 13 * _phoneToolZoom,
      fontWeight: FontWeight.w400,
      height: 1.8,
      decoration: uri == null ? TextDecoration.none : TextDecoration.underline,
      decorationColor: colors.border,
    );
    final face = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(source['title'] as String, style: style),
        Text(
          url,
          style: style.copyWith(
            fontSize: 12 * _phoneToolZoom,
            letterSpacing: -.005 * 12 * _phoneToolZoom,
          ),
        ),
      ],
    );
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4 * _phoneToolZoom),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (uri == null)
            face
          else
            Semantics(
              link: true,
              child: InkWell(
                mouseCursor: SystemMouseCursors.click,
                hoverColor: Colors.transparent,
                highlightColor: Colors.transparent,
                splashFactory: NoSplash.splashFactory,
                onTap: () async {
                  try {
                    await launchUrl(uri, mode: LaunchMode.externalApplication);
                  } on PlatformException {
                    /* No extra transcript status in the mock. */
                  }
                },
                child: ConstrainedBox(
                  constraints: const BoxConstraints(
                    minHeight: 44 * _phoneToolZoom,
                  ),
                  child: face,
                ),
              ),
            ),
          if (source['excerpt'] case final String excerpt)
            Padding(
              padding: const EdgeInsets.only(
                top: 3 * _phoneToolZoom,
                bottom: 12 * _phoneToolZoom,
              ),
              child: SelectableText(
                excerpt,
                style: TextStyle(
                  color: colors.textSecondary,
                  fontSize: 12 * _phoneToolZoom,
                  letterSpacing: -.005 * 12 * _phoneToolZoom,
                  fontWeight: FontWeight.w400,
                  height: 1.55,
                ),
              ),
            ),
        ],
      ),
    );
  }
}
