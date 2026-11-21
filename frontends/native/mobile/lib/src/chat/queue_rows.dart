import 'dart:async';

import 'package:flutter/material.dart';

import '../color_tokens.dart';
import '../icons.dart';
import '../phone_motion.dart';
import 'answer_quote.dart';
import 'chat_controller.dart';
import 'composer_choices.dart';

class QueueRows extends StatelessWidget {
  const QueueRows({
    super.key,
    required this.controller,
    required this.maxHeight,
  });

  final ChatController controller;
  final double maxHeight;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return ListenableBuilder(
      listenable: Listenable.merge([controller.queue, controller.status]),
      builder: (context, _) {
        final queue = controller.queue.value;
        final status = controller.status.value;
        if (queue.messages.isEmpty) return const SizedBox.shrink();
        return Semantics(
          label: 'Queued messages',
          container: true,
          child: Container(
            margin: const EdgeInsets.symmetric(horizontal: 16),
            padding: const EdgeInsets.all(6),
            constraints: BoxConstraints(maxHeight: maxHeight),
            decoration: BoxDecoration(
              color: colors.panel,
              border: Border.all(color: colors.border),
              borderRadius: BorderRadius.circular(16),
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 8),
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(minHeight: 28),
                    child: Row(
                      children: [
                        Expanded(
                          child: Text(
                            '${queue.paused ? 'Paused' : 'Queued'} · ${queue.messages.length}',
                            style: TextStyle(
                              color: colors.textMuted,
                              fontSize: 12,
                            ),
                          ),
                        ),
                        if (queue.paused)
                          TextButton(
                            onPressed: status.running || queue.sending != null
                                ? null
                                : controller.resumeQueue,
                            style: TextButton.styleFrom(
                              minimumSize: const Size(0, 32),
                              padding: const EdgeInsets.symmetric(
                                horizontal: 12,
                              ),
                              backgroundColor: colors.raised,
                              foregroundColor: colors.textPrimary,
                              disabledForegroundColor: colors.textMuted,
                              shape: RoundedRectangleBorder(
                                borderRadius: BorderRadius.circular(8),
                              ),
                              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                              animationDuration: phoneMotionDuration(
                                context,
                                0,
                              ),
                            ),
                            child: const Text(
                              'Resume',
                              style: TextStyle(fontSize: 13),
                            ),
                          ),
                      ],
                    ),
                  ),
                ),
                Flexible(
                  child: SingleChildScrollView(
                    child: Column(
                      children: [
                        for (final entry in queue.messages)
                          _QueueRow(
                            key: ValueKey(entry.id),
                            item: entry,
                            send:
                                status.loading ||
                                    status.sending ||
                                    queue.sending != null
                                ? null
                                : () => unawaited(
                                    controller.sendQueued(entry, sendNow: true),
                                  ),
                            remove: queue.sending == entry.id
                                ? null
                                : () => controller.removeQueued(entry),
                            edit: queue.sending == entry.id
                                ? null
                                : (text) => controller.editQueued(entry, text),
                          ),
                      ],
                    ),
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}

class _QueueRow extends StatefulWidget {
  const _QueueRow({
    super.key,
    required this.item,
    this.send,
    this.remove,
    this.edit,
  });

  final QueuedMessage item;
  final VoidCallback? send;
  final VoidCallback? remove;
  final ValueChanged<String>? edit;

  @override
  State<_QueueRow> createState() => _QueueRowState();
}

class _QueueRowState extends State<_QueueRow> {
  final _text = TextEditingController();
  bool _editing = false;

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  void _finish() {
    if (!mounted || !_editing) return;
    setState(() => _editing = false);
    widget.edit?.call(_text.text);
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final message = QuotedMessage.parse(widget.item.text).text;
    final style = TextStyle(color: colors.textSecondary, fontSize: 14);
    final shape = BorderRadius.circular(10);
    return SizedBox(
      height: 44,
      child: _editing
          ? Center(
              child: Focus(
                onFocusChange: (focused) {
                  if (!focused) _finish();
                },
                child: Semantics(
                  label: 'Edit queued message',
                  child: TextField(
                    autofocus: true,
                    controller: _text,
                    onSubmitted: (_) => _finish(),
                    textInputAction: TextInputAction.done,
                    style: TextStyle(color: colors.textPrimary, fontSize: 14),
                    decoration: InputDecoration(
                      isDense: true,
                      filled: true,
                      fillColor: colors.input,
                      contentPadding: const EdgeInsets.symmetric(
                        horizontal: 10,
                        vertical: 10,
                      ),
                      border: OutlineInputBorder(
                        borderRadius: shape,
                        borderSide: BorderSide(color: colors.border),
                      ),
                      focusedBorder: OutlineInputBorder(
                        borderRadius: shape,
                        borderSide: BorderSide(color: colors.border),
                      ),
                    ),
                  ),
                ),
              ),
            )
          : Row(
              spacing: 2,
              children: [
                Expanded(
                  child: Semantics(
                    label: 'Edit queued message',
                    button: true,
                    child: InkWell(
                      borderRadius: shape,
                      onTap: widget.edit == null
                          ? null
                          : () {
                              _text.text = widget.item.text;
                              setState(() => _editing = true);
                            },
                      hoverColor: colors.hover,
                      highlightColor: colors.selected,
                      child: Padding(
                        padding: const EdgeInsets.symmetric(horizontal: 8),
                        child: Align(
                          alignment: Alignment.centerLeft,
                          child: Text(
                            message.isEmpty && widget.item.files.isNotEmpty
                                ? widget.item.files
                                      .map((file) => file.name)
                                      .join(' · ')
                                : message,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: style,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
                _action(
                  'Send now',
                  widget.send,
                  const WebIcon.paperPlane(size: 16),
                  colors,
                  shape,
                ),
                _action(
                  'Remove',
                  widget.remove,
                  const WebIcon.close(size: 16),
                  colors,
                  shape,
                ),
              ],
            ),
    );
  }

  Widget _action(
    String label,
    VoidCallback? onTap,
    Widget icon,
    KantoColors colors,
    BorderRadius shape,
  ) => Semantics(
    label: label,
    button: true,
    enabled: onTap != null,
    child: InkWell(
      onTap: onTap,
      borderRadius: shape,
      hoverColor: colors.hover,
      highlightColor: colors.selected,
      child: SizedBox.square(
        dimension: 44,
        child: Center(
          child: DefaultTextStyle(
            style: TextStyle(
              color: onTap == null ? colors.textMuted : colors.textSecondary,
            ),
            child: icon,
          ),
        ),
      ),
    ),
  );
}
