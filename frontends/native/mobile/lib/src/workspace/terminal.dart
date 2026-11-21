import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../composer/choice_page.dart';
import '../icons.dart';
import '../rust/api.dart' as api;
import 'tool_style.dart';
import 'terminal_screen.dart';

class PhoneTerminal extends StatefulWidget {
  const PhoneTerminal({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.chatId,
  });
  final KantoBridge bridge;
  final String machineId;
  final int chatId;

  @override
  State<PhoneTerminal> createState() => PhoneTerminalState();
}

class PhoneTerminalState extends State<PhoneTerminal> {
  final _input = TextEditingController(text: '\u200b');
  (int, int) _size = (52, 40);
  (int, int)? _sentSize;
  final _focus = FocusNode();
  String? _operationId;
  final _toast = ComposerActionToast();
  api.PhoneTerminalView? _view;
  Timer? _poll;
  Future<void> _commands = Future.value();
  bool _starting = false;
  bool _closing = false;
  bool _uncertain = false;
  (BigInt, (int, int))? _pendingResize;

  (KantoBridge, String, int) get _target =>
      (widget.bridge, widget.machineId, widget.chatId);

  bool _sameSession((KantoBridge, String, int) target, String session) =>
      target == _target && _view?.sessionId == session;

  bool _current((KantoBridge, String, int) target, String session) =>
      mounted && !_closing && _sameSession(target, session);

  bool _accept(
    (KantoBridge, String, int) target,
    String session,
    api.PhoneTerminalView next,
  ) {
    if (!_sameSession(target, session) || next.sessionId != session) {
      return false;
    }
    // A command already in flight can advance the sequence before Close.
    _view = next;
    if (mounted && !_closing) setState(() {});
    return true;
  }

  Future<void> closeSession() async {
    _closing = true;
    _poll?.cancel();
    _toast.clear();
    await _commands;
    final view = _view;
    if (view == null) return;
    try {
      await _close(_target, view);
      _view = null;
    } catch (_) {
      if (mounted) {
        setState(() {
          _closing = false;
          _uncertain = true;
        });
        _scheduleRead();
      }
      rethrow;
    }
  }

  Future<void> _close(
    (KantoBridge, String, int) target,
    api.PhoneTerminalView view,
  ) async {
    await target.$1.phoneTerminalInput(
      target.$2,
      target.$3,
      view.sessionId,
      view.nextSequence,
      '',
      close: true,
    );
  }

  @override
  void dispose() {
    _closing = true;
    _poll?.cancel();
    _toast.clear();
    final target = _target;
    unawaited(
      _commands.then((_) async {
        final view = _view;
        if (view == null) return;
        try {
          await _close(target, view);
        } catch (_) {
          // Disconnected sessions expire.
        }
      }),
    );
    _input.dispose();
    _focus.dispose();
    super.dispose();
  }

  @override
  void didUpdateWidget(PhoneTerminal oldWidget) {
    super.didUpdateWidget(oldWidget);
    final oldTarget = (oldWidget.bridge, oldWidget.machineId, oldWidget.chatId);
    if (_target == oldTarget) return;
    _poll?.cancel();
    _toast.clear();
    final view = _view;
    if (view != null) {
      _commands = _commands.then((_) async {
        try {
          await _close(oldTarget, view);
        } catch (_) {
          // Disconnected sessions expire.
        }
      });
    }
    _view = null;
    _operationId = null;
    _sentSize = null;
    _pendingResize = null;
    _starting = false;
    _closing = false;
    _uncertain = false;
  }

  Future<void> _start() async {
    if (_starting || _closing) return;
    final target = _target;
    _toast.clear();
    final operation = _operationId ??=
        'phone-terminal-${DateTime.now().microsecondsSinceEpoch}';
    setState(() => _starting = true);
    _commands = _commands.then((_) async {
      if (!mounted || target != _target || _closing) return;
      final size = _size;
      final api.PhoneTerminalView next;
      try {
        next = await target.$1.phoneStartTerminal(
          target.$2,
          target.$3,
          operation,
          size.$1,
          size.$2,
        );
      } catch (_) {
        if (mounted && target == _target && !_closing) {
          setState(() => _starting = false);
          _toast.show(context, "Couldn't open Terminal. Try again.");
        }
        return;
      }
      if (!mounted || target != _target || _closing) {
        try {
          await _close(target, next);
        } catch (_) {
          // Disconnected sessions expire.
        }
        return;
      }
      _sentSize = size;
      setState(() {
        _view = next;
        _starting = false;
      });
      _scheduleRead();
      _focus.requestFocus();
    });
    await _commands;
  }

  // The bridge exposes snapshots, not a terminal output subscription. Keep the
  // existing read cadence when healthy and back off after a failed read.
  void _scheduleRead([int delay = 500]) {
    final session = _view?.sessionId;
    if (session == null || _closing || !mounted) return;
    final target = _target;
    _poll?.cancel();
    _poll = Timer(Duration(milliseconds: delay), () {
      _commands = _commands.then((_) async {
        if (!_current(target, session)) return;
        try {
          final next = await target.$1.phoneReadTerminal(
            target.$2,
            target.$3,
            session,
          );
          if (!_accept(target, session, next)) return;
        } catch (_) {
          if (_current(target, session)) {
            _scheduleRead(math.min(delay * 2, 4000));
          }
          return;
        }
        if (_pendingResize != null) await _resize(target, session);
        if (_current(target, session)) {
          _scheduleRead(
            _pendingResize == null ? 500 : math.min(delay * 2, 4000),
          );
        }
      });
    });
  }

  void _send(String text) {
    final session = _view?.sessionId;
    if (session == null || _uncertain || _view?.running != true || _closing) {
      return;
    }
    final target = _target;
    _commands = _commands.then((_) async {
      if (!_current(target, session) || _uncertain || !_view!.running) return;
      if (_pendingResize != null) {
        _warnInput();
        return;
      }
      _toast.clear();
      try {
        final next = await target.$1.phoneTerminalInput(
          target.$2,
          target.$3,
          session,
          _view!.nextSequence,
          text,
        );
        _accept(target, session, next);
      } catch (_) {
        if (_current(target, session)) {
          // The command may have reached the shell; never send it again.
          setState(() => _uncertain = true);
          _warnInput();
        }
      }
    });
  }

  void _warnInput() => _toast.show(
    context,
    'Close and reopen Terminal before sending more input.',
  );

  void _queueResize() {
    final target = _target;
    final session = _view?.sessionId;
    if (session == null ||
        _uncertain ||
        _pendingResize != null ||
        !_current(target, session)) {
      return;
    }
    _commands = _commands.then((_) async {
      if (_pendingResize == null) await _resize(target, session);
    });
  }

  Future<void> _resize(
    (KantoBridge, String, int) target,
    String session,
  ) async {
    if (!_current(target, session) || _uncertain || !_view!.running) return;
    final sequence = _view!.nextSequence;
    final pending = _pendingResize;
    if (pending != null && sequence > pending.$1) {
      // A read confirmed the resize was accepted; don't send that size again.
      _sentSize = pending.$2;
      _pendingResize = null;
    }
    if (_pendingResize == null && _sentSize == _size) return;
    // An unconfirmed resize can retry only with the same size and sequence:
    // the machine deduplicates it, even if the original response was lost.
    final (resizeSequence, size) = _pendingResize ?? (sequence, _size);
    try {
      final next = await target.$1.phoneResizeTerminal(
        target.$2,
        target.$3,
        session,
        resizeSequence,
        size.$1,
        size.$2,
      );
      if (!_accept(target, session, next)) return;
      _pendingResize = null;
      _sentSize = size;
    } catch (_) {
      if (_current(target, session)) _pendingResize = (resizeSequence, size);
    }
  }

  void _resetInput() => _input.value = const TextEditingValue(
    text: '\u200b',
    selection: TextSelection.collapsed(offset: 1),
  );

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    final text = switch (key) {
      LogicalKeyboardKey.escape => '\x1b',
      LogicalKeyboardKey.tab => '\t',
      LogicalKeyboardKey.arrowUp => '\x1b[A',
      LogicalKeyboardKey.arrowDown => '\x1b[B',
      LogicalKeyboardKey.arrowRight => '\x1b[C',
      LogicalKeyboardKey.arrowLeft => '\x1b[D',
      LogicalKeyboardKey.backspace => '\x7f',
      _ => null,
    };
    if (text != null) {
      _send(text);
      return KeyEventResult.handled;
    }
    if (HardwareKeyboard.instance.isControlPressed &&
        key.keyLabel.length == 1) {
      final code = key.keyLabel.toUpperCase().codeUnitAt(0);
      if (code >= 64 && code <= 95) {
        _send(String.fromCharCode(code - 64));
        return KeyEventResult.handled;
      }
    }
    return KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) {
    final view = _view;
    if (view == null) {
      return LayoutBuilder(
        builder: (context, constraints) {
          _size = (
            ((constraints.maxWidth - 18) / terminalCellWidth(context))
                .floor()
                .clamp(2, 200),
            ((constraints.maxHeight - 70) /
                    (16 * MediaQuery.textScalerOf(context).scale(12) / 12))
                .floor()
                .clamp(2, 80),
          );
          return Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              if (_starting)
                const Padding(
                  padding: EdgeInsets.all(16),
                  child: CircularProgressIndicator(strokeWidth: 2),
                )
              else
                Padding(
                  padding: const EdgeInsets.all(12),
                  child: TextButton.icon(
                    onPressed: _start,
                    icon: const WebIcon.phoneTerminal(size: 16),
                    label: const Text('Open Terminal'),
                  ),
                ),
            ],
          );
        },
      );
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Expanded(
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: () => _focus.requestFocus(),
            child: Stack(
              children: [
                Positioned.fill(
                  child: Padding(
                    padding: const EdgeInsets.fromLTRB(12, 10, 6, 4),
                    child: LayoutBuilder(
                      builder: (context, constraints) {
                        _size = (
                          (constraints.maxWidth / terminalCellWidth(context))
                              .floor()
                              .clamp(2, 200),
                          (constraints.maxHeight /
                                  (16 *
                                      MediaQuery.textScalerOf(
                                        context,
                                      ).scale(12) /
                                      12))
                              .floor()
                              .clamp(2, 80),
                        );
                        if (_size != _sentSize) {
                          WidgetsBinding.instance.addPostFrameCallback(
                            (_) => _queueResize(),
                          );
                        }
                        return TerminalScreen(view: view);
                      },
                    ),
                  ),
                ),
                Positioned(
                  left: 12,
                  top: 8,
                  width: 1,
                  height: 17,
                  child: Opacity(
                    opacity: 0,
                    child: Focus(
                      onKeyEvent: _key,
                      child: TextField(
                        focusNode: _focus,
                        controller: _input,
                        enabled: view.running && !_uncertain,
                        autocorrect: false,
                        enableSuggestions: false,
                        smartDashesType: SmartDashesType.disabled,
                        smartQuotesType: SmartQuotesType.disabled,
                        textInputAction: TextInputAction.send,
                        onChanged: (text) {
                          if (_input.value.composing.isValid &&
                              !_input.value.composing.isCollapsed) {
                            return;
                          }
                          if (!text.startsWith('\u200b')) _send('\x7f');
                          final value = text.replaceAll('\u200b', '');
                          if (value.isNotEmpty) _send(value);
                          _resetInput();
                        },
                        onSubmitted: (_) {
                          _send('\r');
                          _resetInput();
                          _focus.requestFocus();
                        },
                        decoration: const InputDecoration(
                          border: InputBorder.none,
                          contentPadding: EdgeInsets.zero,
                        ),
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
        _TerminalKeys(onSend: !view.running || _uncertain ? null : _send),
      ],
    );
  }
}

/// The keys a phone keyboard lacks, in one row of flat chips. Each chip is
/// as wide as its label plus an equal share of the row's room.
class _TerminalKeys extends StatelessWidget {
  const _TerminalKeys({required this.onSend});

  final ValueChanged<String>? onSend;

  /// Label, bytes, and the arrow drawn instead of the label.
  static const _keys = [
    ('Esc', '\x1b', null),
    ('Tab', '\t', null),
    ('Ctrl C', '\x03', null),
    ('Ctrl D', '\x04', null),
    ('↑', '\x1b[A', ToolGlyph.arrowUp),
    ('↓', '\x1b[B', ToolGlyph.arrowDown),
  ];
  static const _arrow = 11.7;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final style = toolText(
      colors.textPrimary,
      size: 11.7,
      weight: FontWeight.w500,
    );
    final ink = onSend == null ? colors.textMuted : colors.textPrimary;
    const gap = 5.4;
    const pad = 10.8;
    return Container(
      color: toolCanvas(context),
      padding: const EdgeInsets.symmetric(horizontal: 7.2, vertical: 5.4),
      child: LayoutBuilder(
        builder: (context, constraints) {
          final scaler = MediaQuery.textScalerOf(context);
          final widths = [
            for (final key in _keys)
              if (key.$3 != null)
                _arrow + pad * 2
              else
                () {
                  final painter = TextPainter(
                    text: TextSpan(text: key.$1, style: style),
                    textScaler: scaler,
                    textDirection: TextDirection.ltr,
                  )..layout();
                  final width = painter.width + pad * 2;
                  painter.dispose();
                  return width;
                }(),
          ];
          final room =
              constraints.maxWidth -
              widths.fold<double>(0, (sum, width) => sum + width) -
              gap * (_keys.length - 1);
          final share = room > 0 ? room / _keys.length : 0.0;
          return SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: [
                for (final (index, key) in _keys.indexed) ...[
                  if (index > 0) const SizedBox(width: gap),
                  Material(
                    color: colors.raised,
                    borderRadius: BorderRadius.circular(9),
                    child: InkWell(
                      onTap: onSend == null ? null : () => onSend!(key.$2),
                      borderRadius: BorderRadius.circular(9),
                      splashFactory: NoSplash.splashFactory,
                      highlightColor: colors.selected,
                      child: SizedBox(
                        width: math.max(toolTouch, widths[index] + share),
                        height: toolTouch,
                        child: Center(
                          child: key.$3 == null
                              ? Text(key.$1, style: style.copyWith(color: ink))
                              : Semantics(
                                  label: key.$1,
                                  child: ToolIcon(
                                    key.$3!,
                                    size: _arrow,
                                    stroke: 1.8,
                                    color: ink,
                                  ),
                                ),
                        ),
                      ),
                    ),
                  ),
                ],
              ],
            ),
          );
        },
      ),
    );
  }
}
