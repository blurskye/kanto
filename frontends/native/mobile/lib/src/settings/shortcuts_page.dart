import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../action_feedback.dart';
import '../bridge.dart';
import '../color_tokens.dart';
import '../composer/choice_page.dart' show ComposerActionToast;
import '../icons.dart';
import 'phone_settings_detail.dart';
import 'settings_widgets.dart';
import 'focus_settings_dialog.dart';

const _groups = <String, List<String>>{
  'General': [
    'app.commands.open',
    'app.chat.new',
    'app.sidebar.toggle',
    'app.settings.open',
    'app.shortcuts.show',
  ],
  'Navigation': ['app.surface.close', 'app.chat.search', 'app.project.search'],
  'Chat': [
    'app.run.stop',
    'app.composer.focus',
    'app.runtime.model.select',
    'app.runtime.mainAgent.select',
    'app.runtime.thinking.select',
  ],
  'Transcript': [
    'app.tools.expand',
    'app.reasoning.toggle',
    'app.message.copyLastFinal',
  ],
};

String shortcutTitle(Map<String, dynamic> row) => switch (row['id']) {
  'app.commands.open' => 'All commands',
  'app.sidebar.toggle' => 'Sidebar',
  'app.settings.open' => 'Settings',
  'app.shortcuts.show' => 'All shortcuts',
  _ => row['title'] as String,
};

class ShortcutsPage extends StatefulWidget {
  const ShortcutsPage({super.key, required this.bridge});
  final KantoBridge bridge;
  @override
  State<ShortcutsPage> createState() => _ShortcutsPageState();
}

class _ShortcutsPageState extends State<ShortcutsPage> {
  Map<String, dynamic>? _page;
  String _query = '';
  bool _busy = false;
  int _request = 0;
  Timer? _retry;
  final _toast = ComposerActionToast();

  @override
  void initState() {
    super.initState();
    unawaited(_load(widget.bridge, _request));
  }

  @override
  void didUpdateWidget(ShortcutsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!identical(oldWidget.bridge, widget.bridge)) {
      _retry?.cancel();
      _toast.clear();
      _page = null;
      _busy = false;
      unawaited(_load(widget.bridge, ++_request));
    }
  }

  @override
  void dispose() {
    _retry?.cancel();
    _toast.clear();
    super.dispose();
  }

  bool _current(KantoBridge bridge, int request) =>
      mounted && identical(bridge, widget.bridge) && request == _request;

  Map<String, dynamic>? _decodePage(String reply) {
    try {
      final page = jsonDecode(reply);
      if (page is Map<String, dynamic> &&
          page['rows'] is List &&
          page['overrides'] is Map) {
        return page;
      }
    } on FormatException {
      // An unreadable reply is not a reason to replay a write.
    }
    return null;
  }

  // These bindings belong to the device, not the selected machine.
  Future<void> _load(KantoBridge bridge, int request, [int delay = 1]) async {
    try {
      final page = _decodePage(await bridge.shortcutSettings());
      if (page == null) throw const FormatException();
      if (_current(bridge, request)) {
        setState(() {
          _page = page;
          _busy = false;
        });
      }
    } catch (_) {
      if (_current(bridge, request)) {
        _retry = Timer(Duration(seconds: delay), () {
          unawaited(_load(bridge, request, delay < 16 ? delay * 2 : 30));
        });
      }
    }
  }

  Future<void> _save(KantoBridge bridge, Map<String, dynamic> overrides) async {
    if (!mounted || !identical(bridge, widget.bridge) || _busy) {
      throw StaleAction.shortcuts;
    }
    final request = ++_request;
    _retry?.cancel();
    setState(() => _busy = true);
    var readingBack = false;
    try {
      final reply = await bridge.saveShortcutSettings(jsonEncode(overrides));
      if (!_current(bridge, request)) return;
      final page = _decodePage(reply);
      if (page != null) {
        setState(() => _page = page);
      } else {
        readingBack = true;
        unawaited(_load(bridge, request));
      }
    } finally {
      if (!readingBack && _current(bridge, request)) {
        setState(() => _busy = false);
      }
    }
  }

  List<Map<String, dynamic>> get _rows =>
      (_page?['rows'] as List? ?? []).cast<Map<String, dynamic>>();

  Future<void> _edit(Map<String, dynamic> row, {bool add = false}) async {
    _toast.clear();
    final bridge = widget.bridge;
    final overrides = Map<String, dynamic>.from(_page!['overrides'] as Map);
    await showFocusSettingsDialog<void>(
      context,
      builder: (_) => _ShortcutEditor(
        row: row,
        adding: add,
        overrides: overrides,
        onSave: (next) => _save(bridge, next),
      ),
    );
  }

  Future<void> _add() async {
    _toast.clear();
    final bridge = widget.bridge;
    final row = await showFocusSettingsDialog<Map<String, dynamic>>(
      context,
      bottom: true,
      builder: (context) => Dialog(
        insetPadding: EdgeInsets.zero,
        child: ConstrainedBox(
          constraints: BoxConstraints(
            maxHeight: MediaQuery.sizeOf(context).height * .8,
          ),
          child: SingleChildScrollView(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                const Padding(
                  padding: EdgeInsets.all(16),
                  child: Text('Add keybinding'),
                ),
                for (final row in _rows.where((r) => r['editable'] == true))
                  TextButton(
                    onPressed: (row['chords'] as List).length >= 2
                        ? null
                        : () => Navigator.pop(context, row),
                    child: Align(
                      alignment: Alignment.centerLeft,
                      child: Text(shortcutTitle(row)),
                    ),
                  ),
                TextButton(
                  onPressed: () => Navigator.pop(context),
                  child: const Text('Cancel'),
                ),
              ],
            ),
          ),
        ),
      ),
    );
    if (row != null && mounted && identical(bridge, widget.bridge)) {
      await _edit(row, add: true);
    }
  }

  Future<void> _restore() async {
    _toast.clear();
    final bridge = widget.bridge;
    final confirmed = await showFocusSettingsDialog<bool>(
      context,
      builder: (context) => AlertDialog(
        title: const Text('Restore default shortcuts?'),
        content: const Text(
          'Replace all custom shortcuts on this device with the defaults?',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Restore defaults'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;
    try {
      await _save(bridge, {});
    } catch (error) {
      if (mounted && ModalRoute.isCurrentOf(context) != false) {
        _toast.show(
          context,
          StaleAction.messageFor(error) ?? "Couldn't restore the shortcuts. Try again.",
        );
      }
    }
  }

  Widget _keys(String label) {
    final colors = KantoColors.of(context);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        for (final key in label.split('+'))
          Container(
            margin: const EdgeInsets.only(left: 3),
            padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 3),
            decoration: BoxDecoration(
              color: colors.raised,
              border: Border.all(color: colors.border),
              borderRadius: BorderRadius.circular(4),
            ),
            child: Text(
              key,
              style: TextStyle(
                fontFamily: 'Phone Mono',
                color: colors.textMuted,
                fontSize: 10,
                height: 1.5,
              ),
            ),
          ),
      ],
    );
  }

  Widget _row(Map<String, dynamic> row) {
    final colors = KantoColors.of(context);
    final editable = row['editable'] == true;
    final when = row['always'] == true
        ? 'Always'
        : row['id'] == 'app.surface.close'
        ? 'Something is open'
        : row['id'] == 'app.run.stop'
        ? 'A run is going'
        : 'Not typing';
    final labels = (row['labels'] as List).cast<String>();
    return InkWell(
      onTap: editable && !_busy ? () => _edit(row) : null,
      child: SizedBox(
        height: 62,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 11),
          child: Row(
            children: [
              Expanded(
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      shortcutTitle(row),
                      style: const TextStyle(
                        fontSize: 13,
                        fontWeight: FontWeight.w400,
                      ),
                    ),
                    const SizedBox(height: 4),
                    Text(
                      when,
                      style: TextStyle(
                        fontFamily: 'Phone Mono',
                        color: colors.textMuted,
                        fontSize: 11,
                        height: 1.5,
                      ),
                    ),
                  ],
                ),
              ),
              if (labels.isEmpty)
                Text(
                  'Unassigned',
                  style: TextStyle(fontSize: 11, color: colors.textMuted),
                )
              else
                Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [for (final label in labels) _keys(label)],
                ),
              if (!editable)
                Padding(
                  padding: const EdgeInsets.only(left: 14),
                  child: Text(
                    'Built-in',
                    style: TextStyle(fontSize: 12, color: colors.textMuted),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final needle = _query.trim().toLowerCase();
    final rows = _rows
        .where(
          (r) => '${shortcutTitle(r)} ${r['description']} ${r['labels']}'
              .toLowerCase()
              .contains(needle),
        )
        .toList();
    return PhoneSettingsDetail(
      title: 'Keyboard shortcuts',
      surfaceColor: focusSettingsBackground(context),
      children: [
        PhoneSettingsCard(
          children: [
            Padding(
              padding: const EdgeInsets.all(11),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  SizedBox(
                    height: 46,
                    child: TextField(
                      onChanged: (value) => setState(() => _query = value),
                      style: const TextStyle(fontSize: 14),
                      decoration: InputDecoration(
                        hintText: 'Search keybindings',
                        hintStyle: TextStyle(color: colors.textMuted),
                        prefixIcon: const Padding(
                          padding: EdgeInsets.all(10),
                          child: WebIcon.search(size: 16),
                        ),
                        prefixIconConstraints: const BoxConstraints.tightFor(
                          width: 36,
                          height: 44,
                        ),
                        contentPadding: const EdgeInsets.symmetric(
                          horizontal: 12,
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(height: 7),
                  Row(
                    children: [
                      OutlinedButton.icon(
                        onPressed: _page == null || _busy ? null : _add,
                        icon: const WebIcon.plus(size: 16),
                        label: const Text('Add keybinding'),
                      ),
                      const SizedBox(width: 7),
                      SizedBox(
                        width: 44,
                        child: OutlinedButton(
                          onPressed: _page == null || _busy ? null : _restore,
                          style: OutlinedButton.styleFrom(
                            padding: EdgeInsets.zero,
                          ),
                          child: const WebIcon.restore(size: 18),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),
        for (final group in _groups.entries)
          if (rows.any((r) => group.value.contains(r['id']))) ...[
            Padding(
              padding: EdgeInsets.only(
                top: group.key == 'General' ? 20 : 26,
                bottom: 11,
              ),
              child: Text(
                group.key,
                style: const TextStyle(
                  fontSize: 14,
                  height: 1.5,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
            Container(
              clipBehavior: Clip.antiAlias,
              decoration: BoxDecoration(
                color: colors.panel,
                border: Border.all(color: colors.border),
                borderRadius: BorderRadius.circular(12),
              ),
              child: Column(
                children: [
                  for (final id in group.value.where(
                    (id) => rows.any((r) => r['id'] == id),
                  )) ...[
                    if (id !=
                        group.value.firstWhere(
                          (id) => rows.any((r) => r['id'] == id),
                        ))
                      Divider(height: 1, thickness: 1, color: colors.border),
                    _row(rows.firstWhere((r) => r['id'] == id)),
                  ],
                ],
              ),
            ),
          ],
        if (rows.isEmpty && _page != null)
          const SettingsNote('No matching shortcuts.'),
        const SizedBox(height: 12),
        Text(
          'Shortcuts pause while typing; Escape stays available.',
          style: TextStyle(fontSize: 11, color: colors.textMuted),
        ),
      ],
    );
  }
}

class _ShortcutEditor extends StatefulWidget {
  const _ShortcutEditor({
    required this.row,
    required this.overrides,
    required this.onSave,
    required this.adding,
  });
  final Map<String, dynamic> row;
  final Map<String, dynamic> overrides;
  final Future<void> Function(Map<String, dynamic>) onSave;
  final bool adding;
  @override
  State<_ShortcutEditor> createState() => _ShortcutEditorState();
}

class _ShortcutEditorState extends State<_ShortcutEditor> {
  late int? _index = widget.adding || (widget.row['chords'] as List).isEmpty
      ? null
      : 0;
  Map<String, dynamic>? _candidate;
  String? _label;
  bool _busy = false;
  final _focus = FocusNode();
  final _toast = ComposerActionToast();
  @override
  void dispose() {
    _toast.clear();
    _focus.dispose();
    super.dispose();
  }

  Future<void> _submit({bool remove = false, bool restore = false}) async {
    final next = Map<String, dynamic>.from(widget.overrides);
    final id = widget.row['id'] as String;
    if (restore) {
      next.remove(id);
    } else {
      final chords = List<dynamic>.from(widget.row['chords'] as List);
      if (remove) {
        chords.removeAt(_index!);
      } else if (_index == null) {
        chords.add(_candidate!);
      } else {
        chords[_index!] = _candidate!;
      }
      next[id] = chords;
    }
    _toast.clear();
    setState(() => _busy = true);
    try {
      await widget.onSave(next);
      if (mounted) Navigator.pop(context);
    } catch (error) {
      if (mounted) {
        setState(() => _busy = false);
        _toast.show(
          context,
          StaleAction.messageFor(error) ?? "Couldn't save the shortcut. Try again.",
        );
      }
    }
  }

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: !_busy,
    child: AlertDialog(
      title: Text(shortcutTitle(widget.row)),
      content: SizedBox(
        width: 360,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const Text(
                'Choose a binding, then press the keys you want.',
                style: TextStyle(fontSize: 12),
              ),
              const SizedBox(height: 12),
              for (var i = 0; i < (widget.row['labels'] as List).length; i++)
                Row(
                  children: [
                    OutlinedButton(
                      onPressed: _busy
                          ? null
                          : () {
                              _toast.clear();
                              setState(() {
                                _index = i;
                                _candidate = null;
                                _label = null;
                              });
                              _focus.requestFocus();
                            },
                      child: Text(widget.row['labels'][i] as String),
                    ),
                    TextButton(
                      onPressed: _busy
                          ? null
                          : () {
                              _index = i;
                              _submit(remove: true);
                            },
                      child: const Text('Remove'),
                    ),
                  ],
                ),
              if ((widget.row['chords'] as List).length < 2)
                OutlinedButton(
                  onPressed: _busy
                      ? null
                      : () {
                          _toast.clear();
                          setState(() {
                            _index = null;
                            _candidate = null;
                            _label = null;
                          });
                          _focus.requestFocus();
                        },
                  child: const Text('Add shortcut'),
                ),
              const SizedBox(height: 12),
              Focus(
                autofocus: true,
                focusNode: _focus,
                onKeyEvent: (node, event) {
                  if (event is! KeyDownEvent ||
                      _busy ||
                      event.logicalKey == LogicalKeyboardKey.tab ||
                      event.logicalKey == LogicalKeyboardKey.escape) {
                    return KeyEventResult.ignored;
                  }
                  final keyboard = HardwareKeyboard.instance;
                  final key = event.logicalKey.keyLabel;
                  if ([
                    LogicalKeyboardKey.controlLeft,
                    LogicalKeyboardKey.controlRight,
                    LogicalKeyboardKey.shiftLeft,
                    LogicalKeyboardKey.shiftRight,
                    LogicalKeyboardKey.altLeft,
                    LogicalKeyboardKey.altRight,
                    LogicalKeyboardKey.metaLeft,
                    LogicalKeyboardKey.metaRight,
                  ].contains(event.logicalKey)) {
                    return KeyEventResult.handled;
                  }
                  final label = [
                    if (keyboard.isControlPressed) 'Ctrl',
                    if (keyboard.isAltPressed) 'Alt',
                    if (keyboard.isShiftPressed) 'Shift',
                    if (keyboard.isMetaPressed) 'Command',
                    key,
                  ].join('+');
                  _toast.clear();
                  setState(() {
                    _label = label;
                    _candidate = {
                      'key': key.length == 1
                          ? key.toLowerCase()
                          : key.replaceAll(' ', ''),
                      'control': keyboard.isControlPressed,
                      'meta': keyboard.isMetaPressed,
                      'alt': keyboard.isAltPressed,
                      'shift': keyboard.isShiftPressed,
                    };
                  });
                  return KeyEventResult.handled;
                },
                child: Semantics(
                  label: 'Record shortcut',
                  button: true,
                  child: OutlinedButton(
                    onPressed: _focus.requestFocus,
                    child: Text(
                      _label ??
                          (_index == null
                              ? 'Press keys to add…'
                              : 'Press keys to replace…'),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: _busy || widget.row['custom'] != true
              ? null
              : () => _submit(restore: true),
          child: const Text('Restore default'),
        ),
        TextButton(
          onPressed: _busy ? null : () => Navigator.pop(context),
          child: const Text('Cancel'),
        ),
        FilledButton(
          onPressed: _busy || _candidate == null ? null : _submit,
          child: Text(_busy ? 'Saving…' : 'Save'),
        ),
      ],
    ),
  );
}
