import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../composer/choice_page.dart';
import '../icons.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import 'tool_style.dart';
import 'code_controller.dart';

class PhoneEditor extends StatefulWidget {
  const PhoneEditor({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.chatId,
    required this.onDirtyChanged,
    required this.onFileChanged,
    required this.beforeCheckout,
  });
  final KantoBridge bridge;
  final String machineId;
  final int chatId;
  final ValueChanged<bool> onDirtyChanged;

  /// The file on screen, for the Tools sheet's line under Editor.
  final ValueChanged<String?> onFileChanged;
  final Future<void> Function() beforeCheckout;

  @override
  State<PhoneEditor> createState() => _PhoneEditorState();
}

class _Buffer {
  _Buffer(this.file)
    : text = CodeController(text: file.content, path: file.path);
  api.PhoneFile file;
  final CodeController text;
  bool get dirty => text.text != file.content;
}

class _PhoneEditorState extends State<PhoneEditor> {
  final Map<String, _Buffer> _buffers = {};
  String? _active;
  String? _opening;
  final _toast = ComposerActionToast();
  int _checkoutVersion = 0;
  bool _saving = false;
  bool _changingCheckout = false;
  bool _explorer = false;
  String? _reported;

  @override
  void dispose() {
    _toast.clear();
    for (final buffer in _buffers.values) {
      buffer.text.dispose();
    }
    super.dispose();
  }

  void _files() {
    _toast.clear();
    setState(() => _explorer = !_explorer);
  }

  Future<void> _openFile(String path) async {
    if (_opening != null || _changingCheckout) return;
    _toast.clear();
    setState(() => _explorer = false);
    if (_buffers.containsKey(path)) {
      setState(() => _active = path);
      return;
    }
    setState(() => _opening = path);
    try {
      final file = await widget.bridge.phoneOpenFile(
        widget.machineId,
        widget.chatId,
        path,
      );
      if (!mounted) return;
      final buffer = _Buffer(file);
      var lastText = buffer.text.text;
      buffer.text.addListener(() {
        if (!mounted) return;
        if (lastText != buffer.text.text) {
          lastText = buffer.text.text;
          _toast.clear();
        }
        setState(() {});
        _dirtyChanged();
      });
      setState(() {
        _buffers[path] = buffer;
        if (_opening == path) {
          _active = path;
          _opening = null;
        }
      });
    } catch (_) {
      if (mounted) {
        setState(() => _opening = null);
        _toast.show(context, "Couldn't open the file. Try again.");
      }
    }
  }

  Future<void> _checkout() async {
    if (_saving || _opening != null || _changingCheckout) return;
    _toast.clear();
    if (_hasDirtyFiles) {
      _showCheckoutGuard();
      return;
    }
    try {
      final checkout = await widget.bridge.phoneCheckout(
        widget.machineId,
        widget.chatId,
      );
      if (!mounted) return;
      final choice =
          await showPhoneSheet<({api.PhoneBranch? branch, String? worktree})>(
            context: context,
            backgroundColor: KantoColors.of(context).panel,
            builder: (sheet) => SafeArea(
              child: SizedBox(
                height: MediaQuery.sizeOf(context).height * .65,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    ToolRow(
                      title: const Text('Branch / worktree'),
                      trailing: ToolButton(
                        onPressed: () => Navigator.pop(sheet),
                        child: const WebIcon.close(size: 12),
                      ),
                    ),
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 16),
                      child: Text(
                        checkout.path,
                        style: TextStyle(
                          fontSize: 12,
                          color: KantoColors.of(context).textMuted,
                        ),
                      ),
                    ),
                    Expanded(
                      child: ListView(
                        children: [
                          const ToolRow(dense: true, title: Text('Branch')),
                          for (final branch in checkout.branches)
                            ToolRow(
                              dense: true,
                              minTileHeight: 44,
                              title: Text(
                                branch.name,
                                style: const TextStyle(fontSize: 14),
                              ),
                              trailing: branch.name == checkout.branch
                                  ? const WebIcon.check(size: 16)
                                  : null,
                              onTap: branch.name == checkout.branch
                                  ? null
                                  : () => Navigator.pop(sheet, (
                                      branch: branch,
                                      worktree: null,
                                    )),
                            ),
                          const ToolRow(dense: true, title: Text('Worktree')),
                          for (final path in checkout.worktrees)
                            ToolRow(
                              dense: true,
                              minTileHeight: 44,
                              title: Text(
                                path,
                                style: const TextStyle(fontSize: 14),
                              ),
                              trailing: path == checkout.path
                                  ? const WebIcon.check(size: 16)
                                  : null,
                              onTap: path == checkout.path
                                  ? null
                                  : () => Navigator.pop(sheet, (
                                      branch: null,
                                      worktree: path,
                                    )),
                            ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          );
      if (choice == null || !mounted) return;
      final target = choice.branch?.name ?? choice.worktree!;
      final confirmed = await showPhoneDialog<bool>(
        context: context,
        builder: (dialog) => ToolDialog(
          title: Text('Switch to $target?'),
          content: const Text(
            'The editor, agent and Terminal use the same working copy. The open Terminal will close.',
          ),
          actions: [
            ToolButton(
              onPressed: () => Navigator.pop(dialog, false),
              child: const Text('Cancel'),
            ),
            ToolButton(
              onPressed: () => Navigator.pop(dialog, true),
              child: const Text('Switch'),
            ),
          ],
        ),
      );
      if (confirmed != true || !mounted) return;
      if (_hasDirtyFiles) {
        _showCheckoutGuard();
        return;
      }
      setState(() => _changingCheckout = true);
      await widget.beforeCheckout();
      if (!mounted) return;
      await widget.bridge.phoneSelectCheckout(
        widget.machineId,
        widget.chatId,
        branch: choice.branch,
        worktree: choice.worktree,
      );
      if (!mounted) return;
      final buffers = _buffers.values.toList();
      setState(() {
        _buffers.clear();
        _active = null;
        _checkoutVersion++;
      });
      for (final buffer in buffers) {
        buffer.text.dispose();
      }
      _dirtyChanged();
    } catch (_) {
      if (mounted) _toast.show(context, "Couldn't switch. Try again.");
    } finally {
      if (mounted) setState(() => _changingCheckout = false);
    }
  }

  bool get _hasDirtyFiles => _buffers.values.any((buffer) => buffer.dirty);

  void _showCheckoutGuard() => _toast.show(
    context,
    'Save or close changed files before switching branch or worktree.',
  );

  Future<void> _save() async {
    final buffer = _buffers[_active];
    if (buffer == null || !buffer.dirty || _saving || _changingCheckout) return;
    final request = api.PhoneFile(
      directoryId: buffer.file.directoryId,
      path: buffer.file.path,
      revision: buffer.file.revision,
      content: buffer.text.text,
    );
    _toast.clear();
    setState(() => _saving = true);
    try {
      final file = await widget.bridge.phoneSaveFile(
        widget.machineId,
        widget.chatId,
        request,
      );
      if (mounted) {
        setState(() => buffer.file = file);
        _dirtyChanged();
      }
    } catch (_) {
      if (mounted) {
        _toast.show(context, "Couldn't save the file. Try again.");
      }
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  Future<void> _close(String path) async {
    _toast.clear();
    final buffer = _buffers[path]!;
    if (buffer.dirty) {
      final discard = await showPhoneDialog<bool>(
        context: context,
        builder: (context) => ToolDialog(
          title: const Text('Discard changes?'),
          content: Text(path),
          actions: [
            ToolButton(
              onPressed: () => Navigator.pop(context, false),
              child: const Text('Cancel'),
            ),
            ToolButton(
              onPressed: () => Navigator.pop(context, true),
              child: const Text('Discard'),
            ),
          ],
        ),
      );
      if (discard != true || !mounted) return;
    }
    setState(() {
      _buffers.remove(path);
      if (_active == path) _active = _buffers.keys.lastOrNull;
    });
    buffer.text.dispose();
    _dirtyChanged();
  }

  void _dirtyChanged() => widget.onDirtyChanged(_hasDirtyFiles);

  String _language(String path) => switch (path.split('.').last.toLowerCase()) {
    'py' => 'Python',
    'rs' => 'Rust',
    'dart' => 'Dart',
    'js' => 'JavaScript',
    'ts' => 'TypeScript',
    'json' => 'JSON',
    'md' => 'Markdown',
    'yaml' || 'yml' => 'YAML',
    'css' => 'CSS',
    'html' => 'HTML',
    _ => 'Plain text',
  };

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final buffer = _buffers[_active];
    if (_reported != _active) {
      _reported = _active;
      final file = _active;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) widget.onFileChanged(file);
      });
    }
    return Shortcuts(
      shortcuts: const {
        SingleActivator(LogicalKeyboardKey.keyS, control: true): _SaveIntent(),
      },
      child: Actions(
        actions: {
          _SaveIntent: CallbackAction<_SaveIntent>(
            onInvoke: (_) {
              _save();
              return null;
            },
          ),
        },
        child: Stack(
          children: [
            Column(
              children: [
                _tabBar(),
                Expanded(
                  child: Stack(
                    children: [
                      Positioned.fill(child: _code(buffer)),
                      Positioned.fill(
                        child: Offstage(
                          offstage: !_explorer,
                          child: ColoredBox(
                            color: colors.navigationCanvas,
                            child: _FilePicker(
                              key: ValueKey((
                                widget.bridge,
                                widget.machineId,
                                widget.chatId,
                                _checkoutVersion,
                              )),
                              visible: _explorer,
                              bridge: widget.bridge,
                              machineId: widget.machineId,
                              chatId: widget.chatId,
                              onSelected: _openFile,
                              onClose: () => setState(() => _explorer = false),
                              onCheckout: () {
                                setState(() => _explorer = false);
                                _checkout();
                              },
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
                _status(buffer),
              ],
            ),
          ],
        ),
      ),
    );
  }

  Widget _code(_Buffer? buffer) {
    final colors = KantoColors.of(context);
    return _opening != null
        ? const Center(child: CircularProgressIndicator(strokeWidth: 2))
        : buffer == null
        ? Center(
            child: ToolButton(
              onPressed: _files,
              child: const Text('Open file'),
            ),
          )
        : LayoutBuilder(
            builder: (context, constraints) {
              final lines = buffer.text.text.split('\n');
              final selection = buffer.text.selection;
              final activeLine = selection.isValid
                  ? '\n'
                        .allMatches(
                          buffer.text.text.substring(0, selection.extentOffset),
                        )
                        .length
                  : 0;
              final scaler = MediaQuery.textScalerOf(context);
              final lineHeight = 16 * scaler.scale(12) / 12;
              final codeStyle = TextStyle(
                fontFamily: codeFontFamily(context),
                fontSize: 12,
                height: 16 / 12,
                letterSpacing: 0,
                fontWeight: FontWeight.w400,
                color: colors.textPrimary,
              );
              final metrics = TextPainter(
                text: TextSpan(text: 'M', style: codeStyle),
                textScaler: scaler,
                textDirection: TextDirection.ltr,
              )..layout();
              final cellWidth = metrics.width;
              metrics.dispose();
              final width = math.max(
                constraints.maxWidth,
                48 +
                    lines.fold<int>(
                          0,
                          (max, line) => math.max(max, line.length),
                        ) *
                        cellWidth +
                    24,
              );
              return SingleChildScrollView(
                child: SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: SizedBox(
                    width: width,
                    child: Padding(
                      padding: const EdgeInsets.only(top: 11, left: 0),
                      child: Stack(
                        children: [
                          Positioned(
                            left: 24,
                            right: 0,
                            top: activeLine * lineHeight,
                            height: lineHeight,
                            child: ColoredBox(color: colors.raised),
                          ),
                          Positioned.fill(
                            left: 24,
                            child: IgnorePointer(
                              child: CustomPaint(
                                painter: _IndentGuides(
                                  lines,
                                  cellWidth,
                                  lineHeight,
                                  colors.border,
                                ),
                              ),
                            ),
                          ),
                          Row(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              SizedBox(
                                width: 16,
                                child: Text.rich(
                                  TextSpan(
                                    children: [
                                      for (
                                        var line = 0;
                                        line < lines.length;
                                        line++
                                      )
                                        TextSpan(
                                          text:
                                              '${line + 1}${line == lines.length - 1 ? '' : '\n'}',
                                          style: TextStyle(
                                            color: line == activeLine
                                                ? colors.textPrimary
                                                : colors.textMuted,
                                          ),
                                        ),
                                    ],
                                  ),
                                  textAlign: TextAlign.right,
                                  softWrap: false,
                                  style: codeStyle.copyWith(
                                    color: colors.textMuted,
                                  ),
                                ),
                              ),
                              const SizedBox(width: 8),
                              Expanded(
                                child: TextField(
                                  key: ValueKey(_active),
                                  cursorWidth: 1,
                                  cursorColor: colors.textPrimary,
                                  controller: buffer.text,
                                  readOnly: _changingCheckout,
                                  maxLines: null,
                                  autocorrect: false,
                                  enableSuggestions: false,
                                  keyboardType: TextInputType.multiline,
                                  smartDashesType: SmartDashesType.disabled,
                                  smartQuotesType: SmartQuotesType.disabled,
                                  style: codeStyle,
                                  decoration: const InputDecoration(
                                    isCollapsed: true,
                                    filled: false,
                                    border: InputBorder.none,
                                    enabledBorder: InputBorder.none,
                                    focusedBorder: InputBorder.none,
                                    contentPadding: EdgeInsets.zero,
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              );
            },
          );
  }

  /// The Editor's top row, drawn like the other tools' tops: open files as
  /// soft pills, then the files toggle.
  Widget _tabBar() {
    final colors = KantoColors.of(context);
    return ToolTop(
      inset: 7.2,
      end: 3.6,
      child: Row(
        children: [
          Expanded(
            child: SizedBox(
              height: toolTouch,
              child: ListView(
                scrollDirection: Axis.horizontal,
                children: [
                  for (final entry in _buffers.entries) ...[
                    if (entry.key != _buffers.keys.first)
                      const SizedBox(width: 3.6),
                    _FileTab(
                      path: entry.key,
                      active: _active == entry.key,
                      dirty: entry.value.dirty,
                      onSelect: _changingCheckout
                          ? null
                          : () => setState(() => _active = entry.key),
                      onClose: _saving || _changingCheckout
                          ? null
                          : () => _close(entry.key),
                    ),
                  ],
                ],
              ),
            ),
          ),
          const SizedBox(width: 3.6),
          ToolPress(
            label: 'Open file',
            onTap: _changingCheckout ? null : _files,
            child: ToolIcon(
              ToolGlyph.panelRight,
              size: 14.4,
              color: colors.textSecondary,
            ),
          ),
        ],
      ),
    );
  }

  /// The status line: where the file is, Save while it has changes, and its
  /// language.
  Widget _status(_Buffer? buffer) {
    final colors = KantoColors.of(context);
    final style = toolText(colors.textMuted, size: 10.8);
    return Container(
      constraints: const BoxConstraints(minHeight: toolTouch),
      padding: const EdgeInsets.symmetric(horizontal: 10.8),
      decoration: BoxDecoration(
        border: Border(top: BorderSide(color: colors.border)),
      ),
      child: Row(
        children: [
          Expanded(
            child: Text(
              _active ?? '',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: style,
            ),
          ),
          if (buffer?.dirty == true) ...[
            const SizedBox(width: 7.2),
            ToolButton(
              onPressed: _saving ? null : _save,
              style: TextButton.styleFrom(
                foregroundColor: colors.textPrimary,
                padding: const EdgeInsets.symmetric(horizontal: 10.8),
              ),
              child: Text(
                _saving ? 'Saving…' : 'Save',
                style: toolText(colors.textPrimary, size: 10.8),
              ),
            ),
          ],
          if (_active != null) ...[
            const SizedBox(width: 7.2),
            Text(_language(_active!), style: style),
          ],
        ],
      ),
    );
  }
}

/// One open file as a soft pill; the one on screen is raised.
class _FileTab extends StatelessWidget {
  const _FileTab({
    required this.path,
    required this.active,
    required this.dirty,
    required this.onSelect,
    required this.onClose,
  });

  final String path;
  final bool active;
  final bool dirty;
  final VoidCallback? onSelect;
  final VoidCallback? onClose;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final name = path.split('/').last;
    final ink = active ? colors.textPrimary : colors.textSecondary;
    return ConstrainedBox(
      constraints: BoxConstraints(
        maxWidth: MediaQuery.sizeOf(context).width * .7,
      ),
      child: Material(
        color: active ? colors.raised : Colors.transparent,
        borderRadius: BorderRadius.circular(10.8),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Flexible(
              child: Semantics(
                selected: active,
                child: InkWell(
                  onTap: onSelect,
                  borderRadius: BorderRadius.circular(10.8),
                  splashFactory: NoSplash.splashFactory,
                  highlightColor: colors.hover,
                  child: Padding(
                    padding: const EdgeInsets.only(left: 10.8, right: 3.6),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        DefaultTextStyle.merge(
                          style: TextStyle(color: colors.link),
                          child: const WebIcon.fileCode(size: 12.6),
                        ),
                        const SizedBox(width: 6.3),
                        Flexible(
                          child: Text(
                            name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: toolText(
                              ink,
                              size: 12.6,
                              weight: FontWeight.w500,
                            ),
                          ),
                        ),
                        if (dirty) ...[
                          const SizedBox(width: 6.3 + 1.8),
                          Container(
                            width: 6.3,
                            height: 6.3,
                            decoration: BoxDecoration(
                              color: colors.warning,
                              shape: BoxShape.circle,
                            ),
                          ),
                        ],
                      ],
                    ),
                  ),
                ),
              ),
            ),
            ToolPress(
              label: 'Close $path',
              radius: 9,
              onTap: onClose,
              child: ToolIcon(ToolGlyph.x, size: 10.8, stroke: 1.8, color: ink),
            ),
            const SizedBox(width: 1.8),
          ],
        ),
      ),
    );
  }
}

class _IndentGuides extends CustomPainter {
  _IndentGuides(this.lines, this.cellWidth, this.lineHeight, this.color);

  final List<String> lines;
  final double cellWidth;
  final double lineHeight;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()
      ..color = color
      ..strokeWidth = 1;
    for (var row = 0; row < lines.length; row++) {
      var columns = 0;
      for (final char in lines[row].runes) {
        if (char == 32) {
          columns++;
        } else if (char == 9) {
          columns += 4 - columns % 4;
        } else {
          break;
        }
      }
      for (var indent = 0; indent < columns ~/ 4; indent++) {
        final x = indent * 4 * cellWidth + .5;
        canvas.drawLine(
          Offset(x, row * lineHeight),
          Offset(x, (row + 1) * lineHeight),
          paint,
        );
      }
    }
  }

  @override
  bool shouldRepaint(_IndentGuides old) =>
      old.lines != lines ||
      old.cellWidth != cellWidth ||
      old.lineHeight != lineHeight ||
      old.color != color;
}

class _SaveIntent extends Intent {
  const _SaveIntent();
}

class _FilePicker extends StatefulWidget {
  const _FilePicker({
    required super.key,
    required this.visible,
    required this.bridge,
    required this.machineId,
    required this.chatId,
    required this.onCheckout,
    required this.onSelected,
    required this.onClose,
  });
  final KantoBridge bridge;
  final String machineId;
  final int chatId;
  final bool visible;
  final VoidCallback onCheckout;
  final ValueChanged<String> onSelected;
  final VoidCallback onClose;
  @override
  State<_FilePicker> createState() => _FilePickerState();
}

class _FilePickerState extends State<_FilePicker> {
  String _path = '';
  final _listings = <String, api.PhoneDirectory>{};
  Timer? _retry;
  int _read = 0;

  @override
  void initState() {
    super.initState();
    if (widget.visible) unawaited(_load());
  }

  @override
  void didUpdateWidget(_FilePicker oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.visible == oldWidget.visible) return;
    if (widget.visible) {
      unawaited(_load());
    } else {
      _cancelRead();
    }
  }

  @override
  void dispose() {
    _cancelRead();
    super.dispose();
  }

  void _cancelRead() {
    _retry?.cancel();
    _read++;
  }

  Future<void> _load({int delay = 500, bool retryPartial = true}) async {
    _cancelRead();
    final read = _read;
    final path = _path;
    bool current() =>
        mounted && widget.visible && read == _read && path == _path;
    try {
      final listing = await widget.bridge.phoneFiles(
        widget.machineId,
        widget.chatId,
        path,
      );
      if (!current()) return;
      final previous = _listings[path];
      setState(() {
        _listings[path] = listing.truncated && previous != null
            ? api.PhoneDirectory(
                entries: {
                  for (final entry in previous.entries) entry.name: entry,
                  for (final entry in listing.entries) entry.name: entry,
                }.values.toList(),
                truncated: true,
              )
            : listing;
      });
      if (listing.truncated && retryPartial) {
        // Some names can never be listed. Retry a partial response once
        // rather than refreshing it continuously.
        _retry = Timer(Duration(milliseconds: delay), () {
          unawaited(_load(delay: delay, retryPartial: false));
        });
      }
    } catch (_) {
      if (!current()) return;
      _retry = Timer(Duration(milliseconds: delay), () {
        unawaited(
          _load(delay: math.min(delay * 2, 4000), retryPartial: retryPartial),
        );
      });
    }
  }

  void _go(String path) {
    setState(() => _path = path);
    unawaited(_load());
  }

  @override
  Widget build(BuildContext context) => Column(
    children: [
      ToolRow(
        title: const Text('Open file'),
        trailing: ToolButton(
          onPressed: widget.onClose,
          child: const WebIcon.close(size: 12),
        ),
      ),
      ToolRow(
        dense: true,
        leading: const WebIcon.branch(size: 16),
        title: const Text('Branch / worktree', style: TextStyle(fontSize: 14)),
        trailing: const WebIcon.chevronDown(size: 16),
        onTap: widget.onCheckout,
      ),
      if (_path.isNotEmpty)
        ToolRow(
          leading: const WebIcon.back(size: 16),
          title: Text(_path),
          onTap: () => _go(
            _path.contains('/')
                ? _path.substring(0, _path.lastIndexOf('/'))
                : '',
          ),
        ),
      Expanded(child: _listing()),
    ],
  );

  Widget _listing() {
    final listing = _listings[_path];
    if (listing == null) return const SizedBox.shrink();
    return ListView(
      children: [
        if (!listing.truncated && listing.entries.isEmpty)
          const Padding(padding: EdgeInsets.all(12), child: Text('No files.')),
        for (final entry in listing.entries)
          ToolRow(
            dense: true,
            minTileHeight: 44,
            leading: entry.directory
                ? const WebIcon.folder(size: 16)
                : const WebIcon.file(size: 16),
            title: Text(entry.name, style: const TextStyle(fontSize: 14)),
            onTap: () {
              final path = [
                _path,
                entry.name,
              ].where((part) => part.isNotEmpty).join('/');
              if (entry.directory) {
                _go(path);
              } else {
                widget.onSelected(path);
              }
            },
          ),
      ],
    );
  }
}
