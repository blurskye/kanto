import 'dart:async';

import 'package:flutter/material.dart';

import '../color_tokens.dart';
import '../composer/choice_page.dart' show ComposerActionToast;
import '../rust/api.dart' as api;
import '../workspace/subagents.dart';
import 'activity.dart';
import 'attached_files.dart';
import 'chat_controller.dart';
import 'composer_choices.dart';
import 'message_views.dart';
import 'question_card.dart';
import 'script_card.dart';
import 'tool_views.dart';
import 'usage_limit_line.dart';

/// One row of the chat. It listens only to its own row, so a streamed token
/// rebuilds the message it belongs to and nothing else.
///
/// Rows of the transcript column are 18px apart, as on the web. [gapAbove] is
/// false for the top row, which the list's own top padding places. Calls inside
/// a group keep the tool widget's own margin, without a second transcript gap.
class ChatRowView extends StatelessWidget {
  const ChatRowView({
    super.key,
    required this.controller,
    required this.id,
    this.gapAbove = true,
    this.previousId,
    this.onFork,
    this.onQuote,
    this.onBotAsk,
    this.questionAgentName,
  });

  final ChatController controller;
  final String id;
  final bool gapAbove;
  final String? questionAgentName;

  /// The row above this one. A reply that follows a grouped call sits closer
  /// to it, as on the web.
  final String? previousId;
  final ValueChanged<api.ChatSummary>? onFork;
  final ValueChanged<String>? onQuote;
  final ValueChanged<String>? onBotAsk;

  @override
  Widget build(BuildContext context) {
    if (controller.activity(id) case final TurnActivity fold) {
      final open = controller.activityIsOpen(id);
      final ink = KantoColors.of(context).textMuted;
      return Padding(
        padding: EdgeInsets.only(top: gapAbove ? 12 : 0),
        child: Align(
          alignment: AlignmentDirectional.centerStart,
          child: TextButton.icon(
            onPressed: () => controller.toggleOverride(id),
            style: TextButton.styleFrom(foregroundColor: ink),
            iconAlignment: IconAlignment.end,
            icon: Icon(open ? Icons.expand_more : Icons.chevron_right, size: 16),
            label: Text(fold.label),
          ),
        ),
      );
    }
    return ValueListenableBuilder<api.ChatRow>(
      valueListenable: controller.rowNotifier(id),
      builder: (context, row, _) {
        final inGroup = row is api.ChatRow_Tool && row.inGroup;
        final prior = previousId;
        final previous = prior == null
            ? null
            : controller.activity(prior) == null
                ? controller.rowNotifier(prior).value
                : null;
        final afterCall = previous is api.ChatRow_Tool && previous.inGroup;
        final replyAfterGroup =
            row is api.ChatRow_Assistant && previous is api.ChatRow_ToolGroup;
        final grouped =
            inGroup && controller.toolView == api.PhoneToolCallView.compressed;
        final top = gapAbove && !inGroup
            ? (controller.isActivityStep(id)
                ? 2.0
                : afterCall
                ? 10.0
                : replyAfterGroup
                ? 21.0
                : 18.0)
            : 0.0;
        return Padding(
          padding: EdgeInsets.only(top: top, left: grouped ? 12 : 0),
          child: switch (row) {
            api.ChatRow_User(:final text, :final attachments, :final steered) =>
              Column(
                crossAxisAlignment: CrossAxisAlignment.end,
                children: [
                  if (steered)
                    Padding(
                      padding: const EdgeInsets.only(bottom: 4),
                      child: Text(
                        'Sent while it worked',
                        style: TextStyle(
                          color: KantoColors.of(context).textMuted,
                          fontSize: 11,
                        ),
                      ),
                    ),
                  if (attachments.isNotEmpty)
                    SentAttachments(
                      files: attachments,
                      bridge: controller.bridge,
                      machineId: controller.machineId,
                      chatId: controller.chatId,
                    ),
                  if (attachments.isNotEmpty && text.trim().isNotEmpty)
                    const SizedBox(height: 8),
                  if (text.trim().isNotEmpty) UserMessage(text: text),
                ],
              ),
            api.ChatRow_Assistant(:final text) => AssistantMessage(
              text: text,
              onQuote: onQuote,
              shift: replyAfterGroup ? 2 : 0,
              onFork: id.startsWith('m:') && onFork != null
                  ? () async {
                      final toast = ComposerActionToast.forRoute(context);
                      final route = ModalRoute.of(context);
                      toast.clear();
                      final api.ChatSummary chat;
                      try {
                        chat = await controller.bridge.forkChat(
                          controller.machineId,
                          controller.chatId,
                          int.parse(id.substring(2)),
                        );
                      } catch (_) {
                        if (context.mounted && (route?.isCurrent ?? true)) {
                          toast.show(
                            context,
                            "Couldn't fork the chat. Try again.",
                          );
                        }
                        return;
                      }
                      if (context.mounted && (route?.isCurrent ?? true)) {
                        toast.clear();
                        onFork!(chat);
                      }
                    }
                  : null,
            ),
            api.ChatRow_Thinking(:final text, :final streaming) =>
              ThinkingBlock(text: text, streaming: streaming),
            api.ChatRow_ToolGroup(:final summary, :final failed) =>
              ToolGroupHeader(
                summary: summary,
                failed: failed,
                expanded: controller.isGroupOpen(id),
                onTap: () => controller.toggleOverride(id),
              ),
            api.ChatRow_Tool(:final script)
                when script != null &&
                    controller.preferences.value?.codemodeCalls ==
                        api.PhoneCodemodeCallView.script =>
              ScriptCard(
                script: script,
                expanded: controller.isDetailsShown(id),
                onToggle: () => controller.toggleOverride(id),
              ),
            api.ChatRow_Tool(
              :final title,
              :final target,
              :final state,
              :final details,
              :final durationMs,
              :final files,
            ) =>
              ToolLine(
                title: title,
                target: target,
                state: state,
                details: details,
                files: files,
                durationMs: durationMs,
                shown: controller.isDetailsShown(id),
                minimal: !controller.isDetailsShown(id),
                onTap: () => controller.toggleOverride(id),
                onBotAsk: onBotAsk,
                loadAgents: () => controller.bridge.agentRows(controller.machineId),
                loadWorkers: () => controller.bridge.phoneSubagents(
                  controller.machineId,
                  controller.chatId,
                ),
                onOpenWorker: (worker) => showPhoneSubagent(
                  context,
                  bridge: controller.bridge,
                  machineId: controller.machineId,
                  worker: worker,
                  pendingSends: controller.pendingSends,
                ),
              ),
            api.ChatRow_Notice(:final text, :final kind, :final failedRun) =>
              kind == api.NoticeKind.error &&
                      (failedRun != null || controller.canRetryRow(id))
                  ? FailedTurnRow(controller: controller, id: id)
                  : NoticeLine(text: text, kind: kind),
            api.ChatRow_UsageLimit(:final limit) =>
              UsageLimitLine(controller: controller, id: id, limit: limit),
            api.ChatRow_Retry(
              :final delayMs,
              :final attempt,
              :final max,
            ) => _RetryLine(delayMs: delayMs, attempt: attempt, max: max),
            api.ChatRow_Question() => QuestionRow(
              question: row,
              agentName: questionAgentName,
            ),
          },
        );
      },
    );
  }
}

class _RetryLine extends StatefulWidget {
  const _RetryLine({required this.delayMs, required this.attempt, required this.max});

  final int delayMs;
  final int attempt;
  final int max;

  @override
  State<_RetryLine> createState() => _RetryLineState();
}

class _RetryLineState extends State<_RetryLine> {
  late final _until = DateTime.now().add(Duration(milliseconds: widget.delayMs));
  late int _seconds = (widget.delayMs + 999) ~/ 1000;
  Timer? _tick;

  @override
  void initState() {
    super.initState();
    _schedule(widget.delayMs);
  }

  void _schedule(int remaining) {
    if (remaining <= 0) return;
    final next = remaining - (_seconds - 1) * 1000;
    _tick = Timer(Duration(milliseconds: next), () {
      final remaining = _until.difference(DateTime.now()).inMilliseconds;
      setState(() => _seconds = remaining <= 0 ? 0 : (remaining + 999) ~/ 1000);
      _schedule(remaining);
    });
  }

  @override
  void dispose() {
    _tick?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final ink = KantoColors.of(context).textMuted;
    return Row(
      children: [
        Icon(Icons.refresh, size: 14, color: ink),
        const SizedBox(width: 8),
        Flexible(
          child: Text(
            'Rate limited · retrying in ${_seconds}s (${widget.attempt}/${widget.max})',
            style: Theme.of(context).textTheme.bodySmall?.copyWith(color: ink),
          ),
        ),
      ],
    );
  }
}
/// The failure belongs to the transcript, immediately after the failed turn.
class FailedTurnRow extends StatefulWidget {
  const FailedTurnRow({super.key, required this.controller, required this.id});

  final ChatController controller;
  final String id;

  @override
  State<FailedTurnRow> createState() => _FailedTurnRowState();
}

class _FailedTurnRowState extends State<FailedTurnRow> {
  bool _failed = false;
  bool _retrying = false;

  Future<void> _retry() async {
    setState(() {
      _failed = false;
      _retrying = true;
    });
    final ok = await widget.controller.retryFailedTurn(widget.id);
    if (mounted) {
      setState(() {
        _retrying = false;
        _failed = !ok;
      });
    }
  }

  @override
  Widget build(BuildContext context) => ValueListenableBuilder<ChatStatus>(
    valueListenable: widget.controller.status,
    builder: (context, status, _) => ValueListenableBuilder<ComposerQueue>(
      valueListenable: widget.controller.queue,
      builder: (context, queue, _) => Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (!_retrying && !widget.controller.retriedRow(widget.id))
            Wrap(
              spacing: 8,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                Text("Couldn't finish.", style: Theme.of(context).textTheme.bodySmall),
                if (widget.controller.canRetryRow(widget.id))
                  OutlinedButton(
                    style: OutlinedButton.styleFrom(
                      minimumSize: const Size(0, 28),
                      padding: const EdgeInsets.symmetric(horizontal: 10),
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      textStyle: Theme.of(context).textTheme.bodySmall,
                    ),
                    onPressed: status.running || status.sending || status.loading ||
                            queue.sending != null
                        ? null
                        : _retry,
                    child: const Text('Try again'),
                  ),
              ],
            ),
          if (_failed)
            Semantics(
              liveRegion: true,
              child: Text(
                "Couldn't retry. Try again.",
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
            ),
        ],
      ),
    ),
  );
}
