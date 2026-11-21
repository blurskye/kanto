import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart' show OverflowBoxFit;
import 'package:flutter/services.dart';

import '../color_tokens.dart';
import '../dashboard/dashboard_style.dart' show monoFamily;
import '../icons.dart';
import '../phone_motion.dart';
import '../rust/api.dart';
import '../settings/phone_preferences.dart';
import 'code_highlight.dart';

// The phone mock renders its CSS coordinates at 90%.
const _zoom = .9;

class ScriptCard extends StatefulWidget {
  const ScriptCard({
    super.key,
    required this.script,
    required this.expanded,
    required this.onToggle,
  });
  final ToolScript script;
  final bool expanded;
  final VoidCallback onToggle;

  @override
  State<ScriptCard> createState() => _ScriptCardState();
}

class _ScriptCardState extends State<ScriptCard> {
  bool _allOutput = false;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final script = widget.script;
    final failed = script.calls.where((call) => call.failed).length;
    final mono = TextStyle(
      fontFamily: monoFamily,
      fontSize: 12 * _zoom,
      letterSpacing: -.005 * 12 * _zoom,
      height: 1.4,
      color: colors.textSecondary,
      fontWeight: FontWeight.w400,
    );
    var output = script.output.replaceFirst(RegExp(r'\n$'), '');
    try {
      output = const JsonEncoder.withIndent('  ').convert(jsonDecode(output));
    } on FormatException {
      // Plain recorded output is already displayable.
    }
    final lines = output.isEmpty ? <String>[] : output.split('\n');
    final tokens = highlightCode(script.code, 'script.js', colors);
    return LayoutBuilder(
      builder: (context, constraints) => OverflowBox(
        fit: OverflowBoxFit.deferToChild,
        minWidth: constraints.maxWidth + 28 * (1 - _zoom),
        maxWidth: constraints.maxWidth + 28 * (1 - _zoom),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Semantics(
              expanded: widget.expanded,
              child: _ScriptButton(
                onTap: widget.onToggle,
                backgroundHover: true,
                child: ConstrainedBox(
                  constraints: const BoxConstraints(minHeight: 44),
                  child: Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 4 * _zoom,
                      vertical: 6 * _zoom,
                    ),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        const WebIcon.code(size: 15 * _zoom),
                        const SizedBox(width: 8 * _zoom),
                        Expanded(
                          child: Text.rich(
                            TextSpan(
                              children: [
                                const TextSpan(text: 'Ran a script'),
                                TextSpan(
                                  text:
                                      ' · ${script.calls.length} ${script.calls.length == 1 ? 'tool' : 'tools'}',
                                  style: TextStyle(color: colors.textMuted),
                                ),
                              ],
                            ),
                            style: const TextStyle(
                              fontSize: 12 * _zoom,
                              height: 1.6,
                              letterSpacing: -.005 * 12 * _zoom,
                            ),
                          ),
                        ),
                        if (failed > 0) ...[
                          Text(
                            '$failed failed',
                            style: TextStyle(
                              fontSize: 11 * _zoom,
                              height: 1.6,
                              color: colors.danger,
                            ),
                          ),
                          const SizedBox(width: 8 * _zoom),
                        ],
                        widget.expanded
                            ? const WebIcon.chevronDown(size: 12 * _zoom)
                            : const WebIcon.chevronRight(size: 12 * _zoom),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            // CodemodeCall.svelte has no fold transition: disclosure is immediate,
            // including when reduced motion is enabled.
            if (widget.expanded)
              Container(
                margin: const EdgeInsets.only(
                  top: 4 * _zoom,
                  bottom: 12 * _zoom,
                ),
                clipBehavior: Clip.antiAlias,
                decoration: BoxDecoration(
                  color: colors.panel,
                  border: Border.all(color: colors.border, width: 1 * _zoom),
                  borderRadius: BorderRadius.circular(8 * _zoom),
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Semantics(
                      container: true,
                      label: 'Script',
                      child: Stack(
                        children: [
                          SingleChildScrollView(
                            key: const ValueKey('script-code-block'),
                            scrollDirection: Axis.horizontal,
                            child: Padding(
                              padding: const EdgeInsets.fromLTRB(
                                12 * _zoom,
                                10 * _zoom,
                                12 * _zoom,
                                10 * _zoom,
                              ),
                              child: SelectableText.rich(
                                TextSpan(
                                  children: [
                                    for (var i = 0; i < tokens.length; i++) ...[
                                      for (final token in tokens[i])
                                        TextSpan(
                                          text: token.text,
                                          style: TextStyle(
                                            color:
                                                token.style?.color ==
                                                    colors.textPrimary
                                                ? colors.textSecondary
                                                : token.style?.color,
                                          ),
                                        ),
                                      if (i < tokens.length - 1)
                                        const TextSpan(text: '\n'),
                                    ],
                                  ],
                                ),
                                // Match the reference's rendered code baselines;
                                // Flutter's paragraph metrics differ from the pre.
                                style: mono.copyWith(height: 1.75),
                              ),
                            ),
                          ),
                          Positioned(
                            top: 6 * _zoom,
                            right: 6 * _zoom,
                            child: _ScriptCopy(
                              text: script.code,
                              label: 'Copy script',
                              compactHeader: true,
                            ),
                          ),
                        ],
                      ),
                    ),
                    Divider(
                      height: 1 * _zoom,
                      thickness: 1 * _zoom,
                      color: colors.border,
                    ),
                    if (script.calls.isNotEmpty) ...[
                      Padding(
                        key: const ValueKey('script-calls'),
                        padding: const EdgeInsets.symmetric(
                          vertical: 4 * _zoom,
                        ),
                        child: Column(
                          children: [
                            for (final call in script.calls)
                              Padding(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 12 * _zoom,
                                ),
                                child: ConstrainedBox(
                                  constraints: const BoxConstraints(
                                    minHeight: 28 * _zoom,
                                  ),
                                  child: Row(
                                    children: [
                                      SizedBox(
                                        width: 16 * _zoom,
                                        child: DefaultTextStyle.merge(
                                          style: TextStyle(
                                            color: call.failed
                                                ? colors.danger
                                                : colors.success,
                                          ),
                                          child: call.failed
                                              ? const WebIcon.close(
                                                  size: 13 * _zoom,
                                                )
                                              : call.pending
                                              ? const SizedBox()
                                              : const WebIcon.check(
                                                  size: 13 * _zoom,
                                                ),
                                        ),
                                      ),
                                      const SizedBox(width: 8 * _zoom),
                                      Text(
                                        call.name,
                                        style: mono.copyWith(
                                          color: colors.textPrimary,
                                        ),
                                      ),
                                      const SizedBox(width: 8 * _zoom),
                                      Expanded(
                                        child: Text(
                                          call.target,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: mono.copyWith(
                                            color: colors.textMuted,
                                          ),
                                        ),
                                      ),
                                      const SizedBox(width: 8 * _zoom),
                                      Text(
                                        call.durationMs == null
                                            ? ''
                                            : call.durationMs! <
                                                  BigInt.from(1000)
                                            ? '${call.durationMs} ms'
                                            : '${(call.durationMs!.toDouble() / 1000).toStringAsFixed(1)} s',
                                        style: mono.copyWith(
                                          color: colors.textMuted,
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                              ),
                          ],
                        ),
                      ),
                      Divider(
                        height: 1 * _zoom,
                        thickness: 1 * _zoom,
                        color: colors.border,
                      ),
                    ],
                    if (output.isNotEmpty)
                      Padding(
                        padding: const EdgeInsets.fromLTRB(
                          12 * _zoom,
                          6 * _zoom,
                          12 * _zoom,
                          10 * _zoom,
                        ),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            SizedBox(
                              height: 24 * _zoom,
                              child: Row(
                                mainAxisAlignment:
                                    MainAxisAlignment.spaceBetween,
                                children: [
                                  Text(
                                    'Output',
                                    style: TextStyle(
                                      fontSize: 11 * _zoom,
                                      color: colors.textMuted,
                                    ),
                                  ),
                                  _ScriptCopy(
                                    text: output,
                                    label: 'Copy script output',
                                  ),
                                ],
                              ),
                            ),
                            SelectableText(
                              _allOutput ? output : lines.take(8).join('\n'),
                              key: const ValueKey('script-output'),
                              style: mono.copyWith(height: 1.6),
                            ),
                            if (lines.length > 8)
                              Padding(
                                padding: const EdgeInsets.only(top: 6 * _zoom),
                                child: Align(
                                  alignment: Alignment.centerLeft,
                                  child: _ScriptButton(
                                    onTap: () => setState(
                                      () => _allOutput = !_allOutput,
                                    ),
                                    muted: true,
                                    child: Text(
                                      _allOutput
                                          ? 'Show less'
                                          : 'Show all ${lines.length} lines',
                                      style: const TextStyle(
                                        fontSize: 12 * _zoom,
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                          ],
                        ),
                      ),
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _ScriptCopy extends StatefulWidget {
  const _ScriptCopy({
    required this.text,
    required this.label,
    this.compactHeader = false,
  });
  final String text;
  final String label;
  final bool compactHeader;
  @override
  State<_ScriptCopy> createState() => _ScriptCopyState();
}

class _ScriptCopyState extends State<_ScriptCopy> {
  bool _copied = false;
  Timer? _timer;
  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final enabled =
        PhonePreferencesScope.maybeOf(context)?.value?.clipboardCopy ?? true;
    return Tooltip(
      message: _copied ? 'Copied' : widget.label,
      child: _ScriptButton(
        // Only transparent hit padding extends beyond the copy icon,
        // without painting over the code.
        hitPadding: widget.compactHeader
            ? const EdgeInsets.fromLTRB(44 - 24 * _zoom, 0, 0, 44 - 24 * _zoom)
            : EdgeInsets.zero,
        panel: true,
        backgroundHover: true,
        muted: true,
        onTap: !enabled
            ? null
            : () async {
                try {
                  await Clipboard.setData(ClipboardData(text: widget.text));
                  if (!mounted) return;
                  setState(() => _copied = true);
                  _timer?.cancel();
                  _timer = Timer(const Duration(milliseconds: 1600), () {
                    if (mounted) setState(() => _copied = false);
                  });
                } on PlatformException {
                  /* No extra transcript messages. */
                }
              },
        child: Align(
          alignment: Alignment.centerRight,
          widthFactor: 1,
          heightFactor: 1,
          child: Padding(
            padding: const EdgeInsets.all(5 * _zoom),
            child: _copied
                ? const WebIcon.check(size: 14 * _zoom)
                : const WebIcon.copy(size: 14 * _zoom),
          ),
        ),
      ),
    );
  }
}

class _ScriptButton extends StatefulWidget {
  const _ScriptButton({
    required this.onTap,
    required this.child,
    this.panel = false,
    this.backgroundHover = false,
    this.muted = false,
    this.hitPadding = EdgeInsets.zero,
  });
  final VoidCallback? onTap;
  final Widget child;
  final bool panel;
  final bool backgroundHover;
  final bool muted;
  final EdgeInsets hitPadding;
  @override
  State<_ScriptButton> createState() => _ScriptButtonState();
}

class _ScriptButtonState extends State<_ScriptButton> {
  bool _hover = false;
  bool _focus = false;
  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final hot = widget.onTap != null && (_hover || _focus);
    return InkWell(
      mouseCursor: widget.onTap == null
          ? SystemMouseCursors.basic
          : SystemMouseCursors.click,
      onTap: widget.onTap,
      onHover: (value) => setState(() => _hover = value),
      onFocusChange: (value) => setState(() => _focus = value),
      hoverColor: Colors.transparent,
      highlightColor: Colors.transparent,
      splashFactory: NoSplash.splashFactory,
      child: Padding(
        padding: widget.hitPadding,
        child: AnimatedContainer(
          duration: phoneMotionDuration(context, 120),
          curve: Curves.ease,
          decoration: BoxDecoration(
            color: hot && widget.backgroundHover
                ? colors.hover
                : widget.panel
                ? colors.panel
                : Colors.transparent,
            borderRadius: BorderRadius.circular((widget.panel ? 5 : 6) * _zoom),
          ),
          child: AnimatedDefaultTextStyle(
            duration: phoneMotionDuration(context, 120),
            curve: Curves.ease,
            style: DefaultTextStyle.of(context).style.copyWith(
              color: hot
                  ? colors.textPrimary
                  : widget.muted
                  ? colors.textMuted
                  : colors.textSecondary,
            ),
            child: widget.child,
          ),
        ),
      ),
    );
  }
}
