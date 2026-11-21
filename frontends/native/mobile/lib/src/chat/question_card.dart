import 'dart:async';

import 'package:flutter/material.dart';

import '../color_tokens.dart';
import '../icons.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import '../settings/agent_avatar.dart';
import 'chat_controller.dart';

/// The answer controls take the place of the draft, not its toolbar.
class QuestionCard extends StatefulWidget {
  const QuestionCard({
    super.key,
    required this.controller,
    required this.question,
    this.face,
  });

  final ChatController controller;
  final api.ChatRow_Question question;
  final ({String name, String icon})? face;

  @override
  State<QuestionCard> createState() => _QuestionCardState();
}

class _QuestionCardState extends State<QuestionCard> {
  late final _selected = [for (final _ in prompts) <int>{}];
  late final _answers = [for (final _ in prompts) ''];
  final _typed = TextEditingController();
  int _step = 0;
  bool _other = false;
  bool _busy = false;
  String? _feedback;
  List<api.QuestionPrompt> get prompts => widget.question.prompts;

  @override
  void dispose() {
    _typed.dispose();
    super.dispose();
  }

  Future<void> _act({bool dismiss = false}) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _feedback = null;
    });
    final chat = widget.controller;
    final question = widget.question;
    try {
      if (dismiss) {
        final dismissed = await chat.bridge.dismissQuestion(
          chat.machineId,
          question.runId,
          question.questionId,
        );
        chat.closeQuestion(question, dismissed: dismissed);
      } else {
        await chat.answer(question.questionId, [
          for (final choices in _selected) choices.toList()..sort(),
        ], List.of(_answers));
        chat.closeQuestion(question);
      }
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _feedback = dismiss
            ? "Couldn't dismiss the question. Try again."
            : "Couldn't send your answer. Try again.";
      });
    }
  }

  void _pick({int? option, String value = ''}) {
    if (_busy) return;
    if (option != null) {
      _selected[_step]
        ..clear()
        ..add(option);
    } else if (value.isNotEmpty) {
      _selected[_step].clear();
    }
    _answers[_step] = value;
    if (_step + 1 == prompts.length) {
      unawaited(_act());
      return;
    }
    setState(() {
      _step++;
      _other = false;
      _feedback = null;
      _typed.clear();
    });
  }

  bool _canSend(api.QuestionPrompt prompt) {
    final value = _typed.text.trim();
    return !_busy &&
        value.isNotEmpty &&
        (prompt.kind != api.PromptKind.number ||
            double.tryParse(value)?.isFinite == true);
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final face = widget.face;
    final prompt = prompts.isEmpty ? null : prompts[_step];
    final head = TextStyle(color: colors.textSecondary, fontSize: 13);
    final typed =
        prompt != null &&
        (_other ||
            prompt.kind == api.PromptKind.text ||
            prompt.kind == api.PromptKind.number);
    return Padding(
      padding: const EdgeInsets.fromLTRB(2, 4, 2, 6),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 10,
        children: [
          Row(
            spacing: 6,
            children: [
              AgentFace(
                size: 20,
                name: face?.name ?? 'Agent',
                picture: face?.icon ?? '',
              ),
              Expanded(
                child: Text.rich(
                  TextSpan(
                    children: [
                      TextSpan(
                        text: face?.name ?? 'Agent',
                        style: TextStyle(
                          color: colors.textPrimary,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                      const TextSpan(text: ' asks'),
                      if (prompts.length > 1)
                        TextSpan(
                          text: ' · ${_step + 1} of ${prompts.length}',
                          style: TextStyle(color: colors.textMuted),
                        ),
                    ],
                  ),
                  style: head,
                  overflow: TextOverflow.ellipsis,
                  maxLines: 1,
                ),
              ),
              _button(
                context,
                'Dismiss',
                _busy ? null : () => unawaited(_act(dismiss: true)),
                link: true,
              ),
            ],
          ),
          if (prompt != null) ...[
            Text(
              prompt.text,
              style: TextStyle(
                color: colors.textPrimary,
                fontSize: 15,
                height: 22 / 15,
              ),
            ),
            if (typed) ...[
              TextField(
                controller: _typed,
                autofocus: _other,
                enabled: !_busy,
                style: TextStyle(color: colors.textPrimary, fontSize: 15),
                textInputAction: TextInputAction.send,
                keyboardType: prompt.kind == api.PromptKind.number
                    ? const TextInputType.numberWithOptions(
                        decimal: true,
                        signed: true,
                      )
                    : TextInputType.text,
                decoration: InputDecoration(
                  hintText: 'Your answer',
                  filled: true,
                  fillColor: colors.input,
                  contentPadding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 12,
                  ),
                  isDense: true,
                  enabledBorder: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(12),
                    borderSide: BorderSide(color: colors.border),
                  ),
                ),
                onChanged: (_) => setState(() => _feedback = null),
                onSubmitted: (_) {
                  if (_canSend(prompt)) _pick(value: _typed.text.trim());
                },
              ),
              Row(
                spacing: 8,
                children: [
                  if (_other)
                    Expanded(
                      child: _button(
                        context,
                        'Back',
                        _busy
                            ? null
                            : () {
                                setState(() {
                                  _other = false;
                                  _feedback = null;
                                });
                              },
                      ),
                    ),
                  Expanded(
                    child: _button(
                      context,
                      'Send',
                      _canSend(prompt)
                          ? () => _pick(value: _typed.text.trim())
                          : null,
                      primary: true,
                    ),
                  ),
                ],
              ),
            ] else if (prompt.kind == api.PromptKind.checkbox) ...[
              _button(
                context,
                'Yes',
                _busy ? null : () => _pick(value: 'yes'),
                option: true,
              ),
              _button(
                context,
                'No',
                _busy ? null : () => _pick(value: 'no'),
                option: true,
              ),
            ] else ...[
              for (var i = 0; i < prompt.options.length; i++)
                _button(
                  context,
                  prompt.options[i],
                  _busy
                      ? null
                      : () {
                          if (!prompt.multiSelect) {
                            _pick(option: i);
                          } else {
                            setState(() {
                              final choices = _selected[_step];
                              if (!choices.remove(i)) choices.add(i);
                              _feedback = null;
                            });
                          }
                        },
                  option: true,
                  selected: prompt.multiSelect && _selected[_step].contains(i),
                ),
              if (prompt.allowOther)
                _button(
                  context,
                  'Other…',
                  _busy
                      ? null
                      : () {
                          setState(() {
                            _other = true;
                            _feedback = null;
                          });
                        },
                  option: true,
                  muted: true,
                ),
              if (prompt.multiSelect)
                _button(
                  context,
                  'Send',
                  _busy || _selected[_step].isEmpty ? null : () => _pick(),
                  primary: true,
                ),
            ],
          ],
          if (_feedback case final message?)
            Semantics(
              liveRegion: true,
              child: Text(
                message,
                style: TextStyle(color: colors.textSecondary, fontSize: 13),
              ),
            ),
        ],
      ),
    );
  }

  Widget _button(
    BuildContext context,
    String label,
    VoidCallback? onTap, {
    bool link = false,
    bool option = false,
    bool muted = false,
    bool primary = false,
    bool selected = false,
  }) {
    final colors = KantoColors.of(context);
    final ink = link || muted
        ? colors.textSecondary
        : primary
        ? colors.textInverse
        : colors.textPrimary;
    final shape = RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(12),
    );
    return TextButton(
      onPressed: onTap,
      style: ButtonStyle(
        alignment: option ? Alignment.centerLeft : Alignment.center,
        minimumSize: WidgetStatePropertyAll(Size(0, link ? 36 : 44)),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        padding: WidgetStatePropertyAll(
          EdgeInsets.symmetric(horizontal: link ? 8 : 12),
        ),
        shape: WidgetStatePropertyAll(shape),
        foregroundColor: WidgetStateProperty.resolveWith(
          (states) => states.contains(WidgetState.disabled) && primary
              ? colors.textMuted
              : ink,
        ),
        backgroundColor: WidgetStatePropertyAll(
          primary
              ? (onTap == null ? colors.raised : colors.textPrimary)
              : selected
              ? colors.selected
              : link || muted
              ? Colors.transparent
              : colors.raised,
        ),
        overlayColor: WidgetStateProperty.resolveWith((states) {
          if (states.contains(WidgetState.pressed)) {
            return primary
                ? colors.textInverse.withValues(alpha: .18)
                : colors.selected;
          }
          if (states.contains(WidgetState.hovered) ||
              states.contains(WidgetState.focused)) {
            return primary
                ? colors.textInverse.withValues(alpha: .10)
                : colors.hover;
          }
          return null;
        }),
        mouseCursor: WidgetStateProperty.resolveWith(
          (states) => states.contains(WidgetState.disabled)
              ? SystemMouseCursors.basic
              : SystemMouseCursors.click,
        ),
        animationDuration: phoneMotionDuration(context, 0),
        textStyle: WidgetStatePropertyAll(
          TextStyle(
            fontFamily: Theme.of(context).textTheme.bodyMedium?.fontFamily,
            fontSize: link ? 13 : 15,
            fontWeight: link || option ? FontWeight.w400 : FontWeight.w500,
          ),
        ),
      ),
      child: Semantics(selected: selected ? true : null, child: Text(label)),
    );
  }
}

/// A single transcript line, with the lead kept visible before the detail.
class QuestionRow extends StatelessWidget {
  const QuestionRow({super.key, required this.question, this.agentName});

  final api.ChatRow_Question question;
  final String? agentName;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final (lead, icon, tint) = switch (question.status) {
      api.PhoneQuestionStatus.pending => (
        'Waiting for your answer',
        null,
        colors.warning,
      ),
      api.PhoneQuestionStatus.answered => (
        'Answered',
        Icons.check,
        colors.success,
      ),
      api.PhoneQuestionStatus.dismissed => (
        'Dismissed',
        Icons.close,
        colors.textMuted,
      ),
      api.PhoneQuestionStatus.stopped => (
        'Not answered, the run stopped',
        Icons.close,
        colors.textMuted,
      ),
    };
    final detail = question.answers.isNotEmpty
        ? question.answers.join(' · ')
        : question.prompts.map((prompt) => prompt.text).join(' · ');
    final style = TextStyle(color: colors.textSecondary, fontSize: 12);
    return Semantics(
      liveRegion: true,
      child: ConstrainedBox(
        constraints: const BoxConstraints(minHeight: 28),
        child: Row(
          spacing: 6,
          children: [
            SizedBox(
              width: 14,
              child: icon == null
                  ? _QuestionLoader(color: tint)
                  : Icon(icon, size: 13, color: tint),
            ),
            Flexible(
              child: Text.rich(
                TextSpan(
                  children: [
                    if (agentName != null && agentName!.isNotEmpty)
                      TextSpan(
                        text: '$agentName  ',
                        style: TextStyle(
                          color: colors.textPrimary,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                    TextSpan(text: lead),
                    if (detail.isNotEmpty) TextSpan(text: '  $detail'),
                  ],
                ),
                style: style,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _QuestionLoader extends StatefulWidget {
  const _QuestionLoader({required this.color});

  final Color color;

  @override
  State<_QuestionLoader> createState() => _QuestionLoaderState();
}

class _QuestionLoaderState extends State<_QuestionLoader>
    with SingleTickerProviderStateMixin {
  late final _turn = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 1200),
  );

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (phoneReducedMotion(context)) {
      _turn.reset();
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
  Widget build(BuildContext context) => RotationTransition(
    turns: _turn,
    child: DefaultTextStyle(
      style: TextStyle(color: widget.color),
      child: const WebIcon.loaderArc(size: 13),
    ),
  );
}
