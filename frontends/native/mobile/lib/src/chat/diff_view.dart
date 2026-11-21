import 'package:flutter/material.dart';

import '../color_tokens.dart';
import '../workspace/tool_style.dart' show codeFontFamily, codeWrap;
import '../rust/api.dart' as api;
import 'code_highlight.dart';
import 'intraline_diff.dart';

/// Line numbers and context folds use the shared Rust diff, not parsed tool text.
class DiffView extends StatefulWidget {
  const DiffView({
    super.key,
    required this.file,
    this.showPath = true,
    this.full = false,
  });
  final api.DiffFile file;
  final bool showPath;
  final bool full;

  @override
  State<DiffView> createState() => _DiffViewState();
}

class _DiffViewState extends State<DiffView> {
  final Set<int> _open = {};
  List<List<TextSpan>> _before = [];
  List<List<TextSpan>> _after = [];
  api.DiffFile? _highlighted;
  KantoColors? _colors;
  final Map<api.DiffLine, String> _counterparts = {};

  @override
  void didUpdateWidget(covariant DiffView oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.file != oldWidget.file) _open.clear();
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final lines = widget.file.lines;
    if (_highlighted != widget.file || _colors != colors) {
      _before = highlightCode(
        lines
            .where((line) => line.kind != 'add')
            .map((line) => line.text)
            .join('\n'),
        widget.file.path,
        colors,
      );
      _after = highlightCode(
        lines
            .where((line) => line.kind != 'remove')
            .map((line) => line.text)
            .join('\n'),
        widget.file.path,
        colors,
      );
      _counterparts.clear();
      for (var i = 0; i < lines.length;) {
        if (lines[i].kind == 'context') {
          i++;
          continue;
        }
        final removed = <api.DiffLine>[];
        final added = <api.DiffLine>[];
        while (i < lines.length && lines[i].kind != 'context') {
          final line = lines[i++];
          (line.kind == 'remove' ? removed : added).add(line);
        }
        for (var j = 0; j < removed.length && j < added.length; j++) {
          _counterparts[removed[j]] = added[j].text;
          _counterparts[added[j]] = removed[j].text;
        }
      }
      _highlighted = widget.file;
      _colors = colors;
    }
    final written = lines.every((line) => line.oldLine == null);
    final children = <Widget>[];
    for (var i = 0; i < lines.length;) {
      final start = i;
      if (lines[i].kind == 'context') {
        while (i < lines.length && lines[i].kind == 'context') {
          i++;
        }
        final length = i - start;
        if (length > 4 && !widget.full && !_open.contains(start)) {
          if (start > 0) {
            children.add(_line(context, lines[start], colors, written));
            children.add(_line(context, lines[start + 1], colors, written));
          }
          final count =
              length - (start > 0 ? 2 : 0) - (i < lines.length ? 2 : 0);
          children.add(
            Semantics(
              expanded: false,
              child: InkWell(
                onTap: () => setState(() => _open.add(start)),
                child: Container(
                  height: 44,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    border: Border.symmetric(
                      horizontal: BorderSide(color: colors.border),
                    ),
                  ),
                  child: Text(
                    '··· $count unchanged lines · Show',
                    style: TextStyle(color: colors.textMuted, fontSize: 11),
                  ),
                ),
              ),
            ),
          );
          if (i < lines.length) {
            children.add(_line(context, lines[i - 2], colors, written));
            children.add(_line(context, lines[i - 1], colors, written));
          }
        } else {
          for (var index = start; index < i; index++) {
            children.add(_line(context, lines[index], colors, written));
          }
          if (length > 4 && !widget.full) {
            children.add(
              TextButton(
                onPressed: () => setState(() => _open.remove(start)),
                child: Text(
                  'Changes only',
                  style: TextStyle(color: colors.textMuted, fontSize: 11),
                ),
              ),
            );
          }
        }
      } else {
        children.add(_line(context, lines[i++], colors, written));
      }
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (widget.showPath && widget.file.path.isNotEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
            child: Text(
              widget.file.path,
              style: TextStyle(color: colors.textMuted, fontSize: 11),
            ),
          ),
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 12),
          child: codeWrap(context)
              ? Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: children)
              : SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: ConstrainedBox(
              constraints: BoxConstraints(
                minWidth: MediaQuery.sizeOf(context).width - 28,
              ),
              child: IntrinsicWidth(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: children,
                ),
              ),
            ),
          ),
        ),
        if (widget.file.newlineNote != null)
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
            child: Text(
              '\\ ${widget.file.newlineNote}',
              style: TextStyle(color: colors.textMuted, fontSize: 11),
            ),
          ),
      ],
    );
  }

  Widget _line(BuildContext context, api.DiffLine line, KantoColors colors, bool written) {
    final removed = !written && line.kind == 'remove';
    final added = !written && line.kind == 'add';
    final number = removed ? line.oldLine : line.newLine;
    final tokens = removed ? _before : _after;
    final index = (number ?? 1) - 1;
    final spans = index >= 0 && index < tokens.length
        ? tokens[index]
        : [TextSpan(text: line.text)];
    final counterpart = _counterparts[line];
    final emphasized = !written && counterpart != null
        ? emphasizeChanges(
            spans,
            line.text,
            counterpart,
            (removed ? colors.danger : colors.success).withValues(alpha: 0.22),
          )
        : spans;
    final code = SelectableText.rich(
      TextSpan(
        children: [
          if (!written)
            TextSpan(
              text: removed ? '− ' : added ? '+ ' : '  ',
              style: TextStyle(color: colors.textMuted),
            ),
          ...emphasized,
        ],
      ),
      style: TextStyle(
        fontFamily: codeFontFamily(context),
        color: colors.textSecondary,
        fontSize: 11,
        height: 1.75,
      ),
    );
    return Container(
      decoration: BoxDecoration(
        color: removed
            ? colors.diffRemove
            : added
            ? colors.diffAdd
            : Colors.transparent,
        border: removed || added
            ? Border(
                left: BorderSide(
                  color: removed ? colors.danger : colors.success,
                  width: 3,
                ),
              )
            : null,
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Container(
            width: 30,
            padding: const EdgeInsets.only(right: 8),
            child: Text(
              '${number ?? ''}',
              textAlign: TextAlign.right,
              style: TextStyle(
                fontFamily: codeFontFamily(context),
                color: removed
                    ? colors.danger
                    : added
                    ? colors.success
                    : colors.textMuted,
                fontSize: 11,
                height: 1.75,
              ),
            ),
          ),
          const SizedBox(width: 8),
          if (codeWrap(context)) Expanded(child: code) else code,
          const SizedBox(width: 12),
        ],
      ),
    );
  }
}
