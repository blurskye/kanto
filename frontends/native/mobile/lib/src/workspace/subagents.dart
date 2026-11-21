import 'dart:async';

import 'package:flutter/material.dart';

import '../bridge.dart';
import '../chat/chat_screen.dart';
import '../chat/pending_sends.dart';
import '../color_tokens.dart';
import '../composer/choice_page.dart';
import '../icons.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import '../settings/agent_avatar.dart';
import 'tool_style.dart';

/// Opens the same recorded worker detail from the workspace or its tool row.
Future<void> showPhoneSubagent(
  BuildContext context, {
  required KantoBridge bridge,
  required String machineId,
  required api.PhoneWorker worker,
  required PendingSends pendingSends,
}) => Navigator.of(context).push<void>(
  phonePanelRoute(
    context,
    milliseconds: 0,
    builder: (_) => _WorkerDetail(
      bridge: bridge,
      machineId: machineId,
      worker: worker,
      pendingSends: pendingSends,
    ),
  ),
);

class PhoneSubagents extends StatefulWidget {
  const PhoneSubagents({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.chatId,
  });
  final KantoBridge bridge;
  final String machineId;
  final int chatId;

  @override
  State<PhoneSubagents> createState() => _PhoneSubagentsState();
}

class _PhoneSubagentsState extends State<PhoneSubagents> {
  final _pendingSends = PendingSends();
  List<api.PhoneWorker>? _workers;
  Map<String, String> _pictures = const {};
  Timer? _reload;
  StreamSubscription<api.MachineUpdate>? _watch;
  int _generation = 0;
  bool _loading = false;
  bool _refreshPending = false;

  @override
  void initState() {
    super.initState();
    _follow();
  }

  @override
  void didUpdateWidget(PhoneSubagents oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.machineId != widget.machineId ||
        oldWidget.chatId != widget.chatId ||
        oldWidget.bridge != widget.bridge) {
      _stopFollowing();
      _workers = null;
      _pictures = const {};
      _follow();
    }
  }

  void _follow() {
    final generation = _generation;
    final machineId = widget.machineId;
    _watch = widget.bridge.watchMachine(machineId).listen((update) {
      if (generation != _generation) return;
      final refresh = switch (update) {
        api.MachineUpdate_DataChanged(machineId: final source, :final domain) =>
          source == machineId && domain == api.PhoneChangeDomain.all,
        api.MachineUpdate_RunChanged(:final chatId, :final runId) =>
          chatId == widget.chatId ||
              (_workers?.any((worker) => worker.runId == runId) ?? false),
        api.MachineUpdate_RunSettled(:final runId) =>
          _workers?.any((worker) => worker.runId == runId) ?? false,
        _ => false,
      };
      if (refresh) {
        _reload?.cancel();
        _reload = Timer(const Duration(milliseconds: 300), () {
          unawaited(_load());
        });
      }
    }, onError: (Object _) {});
    unawaited(_load());
    unawaited(_loadPictures(generation));
  }

  Future<void> _loadPictures(int generation) async {
    try {
      final agents = await widget.bridge.agentRows(widget.machineId);
      if (mounted && generation == _generation) {
        setState(() => _pictures = {for (final agent in agents) agent.name: agent.icon});
      }
    } catch (_) {
      // Keep the monograms when the pictures cannot be read.
    }
  }

  void _stopFollowing() {
    _generation++;
    _reload?.cancel();
    unawaited(_watch?.cancel());
    _loading = false;
    _refreshPending = false;
  }

  @override
  void dispose() {
    _stopFollowing();
    super.dispose();
  }

  Future<void> _load([int retry = 2]) async {
    if (_loading) {
      _refreshPending = true;
      return;
    }
    final generation = _generation;
    _loading = true;
    try {
      final workers = await widget.bridge.phoneSubagents(
        widget.machineId,
        widget.chatId,
      );
      if (mounted && generation == _generation) {
        setState(() => _workers = workers);
      }
    } catch (_) {
      if (generation == _generation && !_refreshPending) {
        _reload?.cancel();
        _reload = Timer(
          Duration(seconds: retry),
          () => unawaited(_load(retry < 16 ? retry * 2 : retry)),
        );
      }
    } finally {
      if (generation == _generation) {
        _loading = false;
        if (_refreshPending) {
          _refreshPending = false;
          unawaited(_load());
        }
      }
    }
  }

  Future<void> _detail(api.PhoneWorker worker) => showPhoneSubagent(
    context,
    bridge: widget.bridge,
    machineId: widget.machineId,
    worker: worker,
    pendingSends: _pendingSends,
  );

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final workers = _workers;
    if (workers == null) {
      return const Center(child: CircularProgressIndicator(strokeWidth: 2));
    }
    if (workers.isEmpty) {
      return Padding(
        padding: const EdgeInsets.all(18),
        child: Text('No subagents yet.', style: toolText(colors.textMuted)),
      );
    }
    return ListView(
      padding: const EdgeInsets.symmetric(horizontal: 7.2, vertical: 3.6),
      children: [
        for (final worker in workers)
          _WorkRow(worker: worker, picture: _pictures[worker.name] ?? '',
              onTap: () => _detail(worker)),
      ],
    );
  }
}

/// How a subagent's run reads at a glance.
enum _WorkState {
  running('Running'),
  done('Done'),
  failed('Failed'),
  stopped('Stopped');

  const _WorkState(this.label);
  final String label;

  Color tone(KantoColors colors) => switch (this) {
    running => colors.link,
    done => colors.success,
    failed => colors.danger,
    stopped => colors.textMuted,
  };

  static _WorkState of(String status) => switch (status) {
    'Done' => done,
    'Failed' => failed,
    'Stopped' || 'Interrupted' => stopped,
    _ => running,
  };
}

/// One subagent: what it was asked to do, then who and how it is going.
class _WorkRow extends StatelessWidget {
  const _WorkRow({required this.worker, required this.picture, required this.onTap});

  final api.PhoneWorker worker;
  final String picture;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final state = _WorkState.of(worker.status);
    final start = worker.startedAt?.toInt();
    final end = worker.endedAt?.toInt();
    final seconds = start != null && end != null && end >= start
        ? end - start
        : null;

    return Semantics(
      button: true,
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(10.8),
        splashFactory: NoSplash.splashFactory,
        highlightColor: colors.hover,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 64),
          child: Padding(
            padding: const EdgeInsets.all(7.2),
            child: Row(
              children: [
                AgentFace(
                  name: worker.name, picture: picture, size: 28.8,
                  done: !worker.active,
                ),
                const SizedBox(width: 12.6),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        worker.assignment.isEmpty ? worker.name : worker.assignment,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: toolText(
                          colors.textPrimary,
                          weight: FontWeight.w600,
                          height: 1.3,
                        ),
                      ),
                      const SizedBox(height: 2.7),
                      Wrap(
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          Text('${worker.name} · ', style: toolText(colors.textMuted, size: 11.7)),
                          Text(state.label, style: toolText(state.tone(colors), size: 11.7)),
                          if (seconds != null)
                            Text(
                              ' · ${seconds ~/ 60}:${(seconds % 60).toString().padLeft(2, '0')}',
                              style: toolText(colors.textMuted, size: 11.7),
                            ),
                        ],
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

class _WorkerDetail extends StatefulWidget {
  const _WorkerDetail({
    required this.bridge,
    required this.machineId,
    required this.worker,
    required this.pendingSends,
  });
  final KantoBridge bridge;
  final String machineId;
  final api.PhoneWorker worker;
  final PendingSends pendingSends;
  @override
  State<_WorkerDetail> createState() => _WorkerDetailState();
}

class _WorkerDetailState extends State<_WorkerDetail> {
  final _toast = ComposerActionToast();
  bool _stopping = false;

  @override
  void dispose() {
    _toast.clear();
    super.dispose();
  }

  Future<void> _stop() async {
    if (_stopping) return;
    _toast.clear();
    setState(() => _stopping = true);
    try {
      await widget.bridge.stopRun(widget.machineId, widget.worker.runId);
    } catch (_) {
      if (!mounted) return;
      setState(() => _stopping = false);
      if (ModalRoute.isCurrentOf(context) == true) {
        _toast.show(context, "Couldn't stop it. Try again.");
      }
      return;
    }
    if (!mounted) return;
    if (ModalRoute.isCurrentOf(context) == true) {
      Navigator.pop(context);
    } else {
      setState(() => _stopping = false);
    }
  }

  Widget _action(
    KantoColors colors,
    String label,
    ToolGlyph glyph,
    VoidCallback? onPressed, {
    bool destructive = false,
  }) => OutlinedButton(
    onPressed: onPressed,
    style: OutlinedButton.styleFrom(
      foregroundColor: destructive ? colors.danger : colors.textPrimary,
      minimumSize: const Size.fromHeight(48),
      padding: const EdgeInsets.symmetric(horizontal: 12),
      side: BorderSide(color: colors.border),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(10.8)),
    ),
    child: Row(
      children: [
        ToolIcon(glyph),
        const SizedBox(width: 12.6),
        Expanded(child: Text(label)),
        if (!destructive) const WebIcon.chevronRight(size: 14),
      ],
    ),
  );

  @override
  Widget build(BuildContext context) {
    final worker = widget.worker;
    final colors = KantoColors.of(context);
    final status = _WorkState.of(worker.status);
    return Theme(
      data: toolTheme(context),
      child: Scaffold(
        backgroundColor: toolCanvas(context),
        appBar: AppBar(
          title: const Text('Subagents'),
          leading: IconButton(
            tooltip: 'Back',
            onPressed: () => Navigator.pop(context),
            icon: const WebIcon.back(size: 18),
          ),
        ),
        body: ListView(
          padding: const EdgeInsets.all(18),
          children: [
            SelectableText(
              worker.assignment.isEmpty ? worker.name : worker.assignment,
              style: toolText(colors.textPrimary, size: 16, weight: FontWeight.w600),
            ),
            const SizedBox(height: 4),
            Wrap(
              children: [
                Text('${worker.name} · ', style: toolText(colors.textMuted)),
                Text(status.label, style: toolText(status.tone(colors))),
              ],
            ),
            if (worker.model != null) Text(worker.model!),
            const SizedBox(height: 16),
            _action(colors, 'Open conversation', ToolGlyph.chat, () {
              _toast.clear();
              Navigator.of(context).push<void>(
                phonePanelRoute(
                  context,
                  milliseconds: 0,
                  builder: (_) => ChatScreen(
                    bridge: widget.bridge,
                    machineId: widget.machineId,
                    chatId: worker.chatId,
                    title: worker.name,
                    pendingSends: widget.pendingSends,
                  ),
                ),
              );
            }),
            if (worker.active) ...[
              const SizedBox(height: 8),
              _action(
                colors,
                'Stop',
                ToolGlyph.square,
                _stopping ? null : _stop,
                destructive: true,
              ),
            ],
          ],
        ),
      ),
    );
  }
}
