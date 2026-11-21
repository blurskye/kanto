import 'dart:convert';

import 'package:flutter/material.dart';

import 'focus_settings_dialog.dart' show focusSettingsBackground;
import 'package:flutter/services.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import 'phone_settings_detail.dart';
import 'phone_preferences.dart';
import 'settings_widgets.dart';

class SkillsPage extends StatefulWidget {
  const SkillsPage({super.key, required this.bridge, required this.machineId});

  final KantoBridge bridge;
  final String? machineId;

  @override
  State<SkillsPage> createState() => _SkillsPageState();
}

class _SkillsPageState extends State<SkillsPage> {
  final _skills = SettingsRead<List<api.PhoneSkillCopy>>();
  final _feedback = PhoneSettingsFeedback();
  int _resource = 0;
  bool _busy = false;
  final _menu = GlobalKey<PopupMenuButtonState<bool>>();

  @override
  void initState() {
    super.initState();
    _reload();
  }

  @override
  void didUpdateWidget(SkillsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _resource++;
      _busy = false;
      _feedback.clear();
      _skills.cancel(clear: true);
      _reload();
    }
  }

  @override
  void dispose() {
    _feedback.clear();
    _skills.cancel();
    super.dispose();
  }

  void _reload() {
    final machineId = widget.machineId;
    final bridge = widget.bridge;
    if (machineId == null) return;
    _skills.load(
      () async => (await bridge.skillsList(machineId)).entries,
      () => setState(() {}),
    );
  }

  Future<void> _change(
    Future<void> Function() action,
    String failureMessage,
  ) async {
    if (_busy) return;
    final resource = _resource;
    final finish = _feedback.begin(context);
    setState(() => _busy = true);
    try {
      await action();
    } catch (_) {
      finish(failureMessage);
      return;
    } finally {
      if (mounted && resource == _resource) {
        setState(() => _busy = false);
      }
    }
    if (mounted && resource == _resource) _reload();
  }

  Future<void> _openInstaller(bool git) async {
    final machineId = widget.machineId;
    if (machineId == null) return;
    final bridge = widget.bridge;
    final resource = _resource;
    _feedback.clear();
    final preferences = PhonePreferencesScope.maybeOf(context);
    final destination = await Navigator.of(context).push<_InstalledSkill>(
      RawDialogRoute<_InstalledSkill>(
        barrierDismissible: true,
        barrierLabel: 'Close',
        barrierColor: const Color(0x80000000),
        transitionDuration: phoneMotionDuration(context, 140),
        pageBuilder: (_, _, _) {
          final dialog = _SkillInstall(
            bridge: bridge,
            machineId: machineId,
            git: git,
          );
          return preferences == null
              ? dialog
              : PhonePreferencesScope(preferences: preferences, child: dialog);
        },
        transitionBuilder: (_, animation, _, child) => FadeTransition(
          opacity: animation.drive(CurveTween(curve: Curves.easeOut)),
          child: child,
        ),
      ),
    );
    if (destination == null || !mounted || resource != _resource) return;
    _reload();
    if (destination == _InstalledSkill.global) {
      _feedback.begin(context)('Installed globally.');
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final skills = _skills.value;
    Widget heading(String text, double size) => Text(
      text,
      style: TextStyle(
        color: colors.textPrimary,
        fontSize: size,
        fontWeight: FontWeight.w600,
        height: 1.5,
      ),
    );
    Widget paragraph(String text) => Text(
      text,
      style: TextStyle(color: colors.textMuted, fontSize: 12, height: 1.4),
    );
    return PhoneSettingsDetail(
      surfaceColor: focusSettingsBackground(context),
      title: 'Skills',
      children: [
        heading('Skills', 16),
        const SizedBox(height: 16),
        if (widget.machineId == null)
          const SettingsNote('No machine is chosen.'),
        Row(
          children: [
            Expanded(child: heading('Installed', 14)),
            PopupMenuButton<bool>(
              key: _menu,
              popUpAnimationStyle: AnimationStyle.noAnimation,
              tooltip: 'Install',
              enabled: !_busy && widget.machineId != null,
              onSelected: _openInstaller,
              itemBuilder: (_) => [
                for (final (git, label) in [
                  (true, 'From git URL…'),
                  (false, 'From folder…'),
                ])
                  PopupMenuItem(
                    value: git,
                    padding: EdgeInsets.zero,
                    child: _SkillControl(
                      border: false,
                      onPressed: () => Navigator.pop(context, git),
                      child: Text(label),
                    ),
                  ),
              ],
              child: _SkillControl(
                onPressed: _busy || widget.machineId == null
                    ? null
                    : () => _menu.currentState!.showButtonMenu(),
                child: const Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(Icons.add, size: 14),
                    SizedBox(width: 6),
                    Text('Install'),
                    SizedBox(width: 6),
                    Icon(Icons.keyboard_arrow_down, size: 12),
                  ],
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: 16),
        if (skills != null)
          if (skills.isEmpty)
            paragraph('No skills are installed yet.')
          else
            for (final skill in skills)
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: Text(skill.target.name),
                subtitle: Text(
                  [skill.description, skill.scopeLabel].join('\n'),
                ),
                value: skill.enabled,
                onChanged: _busy
                    ? null
                    : (value) => _change(
                        () => widget.bridge.setSkillEnabled(
                          machineId: widget.machineId!,
                          name: skill.target.name,
                          enabled: value,
                        ),
                        value
                            ? "Couldn't turn the skill on. Try again."
                            : "Couldn't turn the skill off. Try again.",
                      ),
              ),
      ],
    );
  }
}

enum _InstalledSkill { global, project }

class _SkillInstall extends StatefulWidget {
  const _SkillInstall({
    required this.bridge,
    required this.machineId,
    required this.git,
  });
  final KantoBridge bridge;
  final String machineId;
  final bool git;
  @override
  State<_SkillInstall> createState() => _SkillInstallState();
}

class _SkillInstallState extends State<_SkillInstall> {
  final _source = TextEditingController();
  final _feedback = PhoneSettingsFeedback();
  final _errorLine = GlobalKey();
  late final _projects = widget.bridge.botProjects(widget.machineId);
  List<dynamic>? _found;
  Map<String, dynamic>? _chosen;
  String? _previewSource;
  String _to = '';
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    _feedback.clear();
    _source.dispose();
    super.dispose();
  }

  Future<void> _preview() async {
    final source = _source.text.trim();
    if (_busy || source.isEmpty) return;
    final finish = _feedback.begin(context);
    final git = RegExp(r'^(https://|ssh://|git@)[^\s]+$').hasMatch(source);
    if (widget.git
        ? !git
        : !(source.startsWith('/') || source.startsWith('~/'))) {
      setState(
        () => _error = widget.git
            ? 'Use an https or ssh git URL.'
            : 'Use a full folder path.',
      );
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final found =
          jsonDecode(
                await widget.bridge.previewSkills(widget.machineId, source),
              )
              as List;
      if (mounted && _source.text.trim() == source) {
        setState(() {
          _found = found;
          _chosen = found.isEmpty ? null : found.first as Map<String, dynamic>;
          _previewSource = source;
        });
      }
    } catch (_) {
      finish("Couldn't preview the skill. Try again.");
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _install() async {
    if (_busy || _chosen == null || _previewSource != _source.text.trim()) {
      return;
    }
    _feedback.clear();
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.bridge.installSkill(
        widget.machineId,
        jsonEncode({
          'source': _previewSource,
          'name': _chosen!['name'],
          'scope': _to.isEmpty ? 'personal' : 'project',
          'project_directory_id': _to.isEmpty ? null : _to,
        }),
      );
      if (mounted) {
        Navigator.of(context).pop(
          _to.isEmpty ? _InstalledSkill.global : _InstalledSkill.project,
        );
      }
    } catch (_) {
      if (mounted) {
        setState(() => _error = "Couldn't install the skill. Try again.");
        WidgetsBinding.instance.addPostFrameCallback((_) {
          final line = _errorLine.currentContext;
          if (line != null) Scrollable.ensureVisible(line);
        });
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _pickPlace(List<api.ProjectChoice> projects) async {
    final chosen = await showPhoneSheet<String>(
      context: context,
      builder: (context) => Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Row(
              children: [
                const Expanded(child: Text('Install to')),
                _SkillControl(
                  onPressed: () => Navigator.pop(context),
                  child: const Text('Close'),
                ),
              ],
            ),
            Flexible(
              child: SingleChildScrollView(
                child: Column(
                  children: [
                    for (final place in [
                      const api.ProjectChoice(value: '', label: 'Global'),
                      ...projects,
                    ])
                      _SkillControl(
                        border: false,
                        selected: _to == place.value,
                        onPressed: () => Navigator.pop(context, place.value),
                        child: Row(
                          children: [
                            Expanded(child: Text(place.label)),
                            if (_to == place.value) const Text('✓ Selected'),
                          ],
                        ),
                      ),
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    );
    if (chosen != null && mounted) {
      _feedback.clear();
      setState(() => _to = chosen);
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final media = MediaQuery.of(context);
    final chosen = _chosen;
    Widget field(String label, Widget child) => Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(label, style: TextStyle(color: colors.textMuted, fontSize: 12)),
        const SizedBox(height: 6),
        child,
      ],
    );
    Widget card(Widget child, {bool code = false}) => Container(
      decoration: BoxDecoration(
        color: code ? colors.canvas : colors.panel,
        border: Border.all(color: colors.border),
        borderRadius: BorderRadius.circular(code ? 8 : 12),
      ),
      clipBehavior: Clip.antiAlias,
      child: child,
    );
    String bytes(int value) {
      if (value < 1024) return '$value B';
      if (value < 1024 * 1024) {
        return '${(value / 1024).toStringAsFixed(value < 10240 ? 1 : 0)} KB';
      }
      return '${(value / 1024 / 1024).toStringAsFixed(1)} MB';
    }

    return SafeArea(
      child: Align(
        alignment: Alignment.bottomCenter,
        child: Padding(
          padding: EdgeInsets.only(bottom: media.viewInsets.bottom),
          child: ConstrainedBox(
            constraints: BoxConstraints(
              maxHeight:
                  (media.size.height -
                      media.viewInsets.bottom -
                      media.padding.top) *
                  .92,
            ),
            child: Material(
              color: colors.panel,
              shape: RoundedRectangleBorder(
                side: BorderSide(color: colors.border),
                borderRadius: const BorderRadius.vertical(
                  top: Radius.circular(16),
                ),
              ),
              clipBehavior: Clip.antiAlias,
              child: DefaultTextStyle(
                style: TextStyle(
                  color: colors.textPrimary,
                  fontSize: 14,
                  fontFamily: 'Phone Sans',
                  letterSpacing: 0,
                ),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Padding(
                      padding: const EdgeInsets.fromLTRB(18, 14, 14, 10),
                      child: Row(
                        children: [
                          Expanded(
                            child: Text(
                              widget.git
                                  ? 'Install from git URL'
                                  : 'Install from folder',
                              style: const TextStyle(
                                fontSize: 15,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                          ),
                          _SkillControl(
                            border: false,
                            onPressed: _busy
                                ? null
                                : () => Navigator.pop(context),
                            child: const Tooltip(
                              message: 'Close',
                              child: Icon(Icons.close, size: 16),
                            ),
                          ),
                        ],
                      ),
                    ),
                    Flexible(
                      child: SingleChildScrollView(
                        padding: const EdgeInsets.all(12),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            field(
                              widget.git ? 'Git URL' : 'Folder',
                              Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  TextField(
                                    controller: _source,
                                    enabled: !_busy,
                                    style: TextStyle(
                                      color: colors.textPrimary,
                                      fontSize: 14,
                                      fontFamily: 'Phone Mono',
                                    ),
                                    decoration: InputDecoration(
                                      hintText: widget.git
                                          ? 'https://github.com/owner/skills.git'
                                          : '/home/you/skills/my-skill',
                                      hintStyle: TextStyle(
                                        color: colors.textMuted,
                                        fontSize: 14,
                                      ),
                                      isDense: true,
                                      filled: false,
                                      constraints: const BoxConstraints(
                                        minHeight: 44,
                                      ),
                                      contentPadding:
                                          const EdgeInsets.symmetric(
                                            horizontal: 10,
                                            vertical: 12,
                                          ),
                                      enabledBorder: OutlineInputBorder(
                                        borderRadius: BorderRadius.circular(8),
                                        borderSide: BorderSide(
                                          color: colors.border,
                                        ),
                                      ),
                                      focusedBorder: OutlineInputBorder(
                                        borderRadius: BorderRadius.circular(8),
                                        borderSide: BorderSide(
                                          color: colors.textMuted,
                                        ),
                                      ),
                                    ),
                                    onChanged: (_) {
                                      _feedback.clear();
                                      setState(() {
                                        _found = null;
                                        _chosen = null;
                                        _previewSource = null;
                                        _error = null;
                                      });
                                    },
                                    onSubmitted: (_) => _preview(),
                                  ),
                                  const SizedBox(height: 8),
                                  _SkillControl(
                                    onPressed:
                                        _busy || _source.text.trim().isEmpty
                                        ? null
                                        : _preview,
                                    child: const Text('Preview'),
                                  ),
                                ],
                              ),
                            ),
                            if (_error != null)
                              Padding(
                                key: _errorLine,
                                padding: const EdgeInsets.only(top: 16),
                                child: Text(
                                  _error!,
                                  style: TextStyle(
                                    color: colors.danger,
                                    fontSize: 12,
                                  ),
                                ),
                              ),
                            if (_found != null) ...[
                              const SizedBox(height: 16),
                              field(
                                _found!.length == 1
                                    ? 'Skill'
                                    : '${_found!.length} skills',
                                card(
                                  Column(
                                    children: [
                                      for (final item in _found!)
                                        _SkillControl(
                                          border: false,
                                          onPressed: _busy
                                              ? null
                                              : () {
                                                  _feedback.clear();
                                                  setState(
                                                    () => _chosen =
                                                        item
                                                            as Map<
                                                              String,
                                                              dynamic
                                                            >,
                                                  );
                                                },
                                          child: Row(
                                            children: [
                                              Expanded(
                                                child: Column(
                                                  crossAxisAlignment:
                                                      CrossAxisAlignment.start,
                                                  children: [
                                                    Text(
                                                      item['name'] as String,
                                                      style: const TextStyle(
                                                        fontWeight:
                                                            FontWeight.w500,
                                                      ),
                                                    ),
                                                    Text(
                                                      item['description']
                                                          as String,
                                                      style: TextStyle(
                                                        color: colors.textMuted,
                                                        fontSize: 12,
                                                        height: 1.45,
                                                      ),
                                                    ),
                                                  ],
                                                ),
                                              ),
                                              if (item['has_scripts'] == true)
                                                Container(
                                                  margin:
                                                      const EdgeInsets.symmetric(
                                                        horizontal: 8,
                                                      ),
                                                  padding:
                                                      const EdgeInsets.symmetric(
                                                        horizontal: 7,
                                                        vertical: 3,
                                                      ),
                                                  decoration: BoxDecoration(
                                                    color: const Color(
                                                      0x2ed9a23b,
                                                    ),
                                                    borderRadius:
                                                        BorderRadius.circular(
                                                          6,
                                                        ),
                                                  ),
                                                  child: const Text(
                                                    'Has scripts',
                                                    style: TextStyle(
                                                      color: Color(0xffd9a23b),
                                                      fontSize: 11,
                                                    ),
                                                  ),
                                                ),
                                              SizedBox(
                                                width: 18,
                                                child:
                                                    chosen?['name'] ==
                                                        item['name']
                                                    ? const Icon(
                                                        Icons.check,
                                                        size: 15,
                                                      )
                                                    : null,
                                              ),
                                            ],
                                          ),
                                        ),
                                    ],
                                  ),
                                ),
                              ),
                            ],
                            if (chosen != null) ...[
                              const SizedBox(height: 16),
                              field(
                                'Files · ${chosen['total_files']}',
                                card(
                                  Padding(
                                    padding: const EdgeInsets.symmetric(
                                      vertical: 4,
                                    ),
                                    child: Column(
                                      children: [
                                        for (final file in chosen['files'])
                                          Padding(
                                            padding: const EdgeInsets.symmetric(
                                              horizontal: 14,
                                            ),
                                            child: ConstrainedBox(
                                              constraints: const BoxConstraints(
                                                minHeight: 30,
                                              ),
                                              child: Row(
                                                children: [
                                                  Expanded(
                                                    child: Text(
                                                      file['path'] as String,
                                                      overflow:
                                                          TextOverflow.ellipsis,
                                                      style: const TextStyle(
                                                        fontFamily:
                                                            'Phone Mono',
                                                        fontSize: 12,
                                                      ),
                                                    ),
                                                  ),
                                                  const SizedBox(width: 12),
                                                  Text(
                                                    bytes(file['bytes'] as int),
                                                    style: TextStyle(
                                                      color: colors.textMuted,
                                                      fontSize: 11,
                                                    ),
                                                  ),
                                                ],
                                              ),
                                            ),
                                          ),
                                        if ((chosen['total_files'] as int) >
                                            (chosen['files'] as List).length)
                                          Padding(
                                            padding: const EdgeInsets.symmetric(
                                              horizontal: 14,
                                              vertical: 6,
                                            ),
                                            child: Text(
                                              '${chosen['total_files'] - (chosen['files'] as List).length} more',
                                              style: TextStyle(
                                                color: colors.textMuted,
                                                fontSize: 12,
                                              ),
                                            ),
                                          ),
                                      ],
                                    ),
                                  ),
                                ),
                              ),
                              const SizedBox(height: 16),
                              field(
                                'SKILL.md',
                                card(
                                  ConstrainedBox(
                                    constraints: const BoxConstraints(
                                      maxHeight: 220,
                                    ),
                                    child: SingleChildScrollView(
                                      padding: const EdgeInsets.all(12),
                                      child: SelectableText(
                                        chosen['instructions'] as String,
                                        style: TextStyle(
                                          color: colors.textPrimary,
                                          fontFamily: 'Phone Mono',
                                          fontSize: 12,
                                          height: 1.55,
                                        ),
                                      ),
                                    ),
                                  ),
                                  code: true,
                                ),
                              ),
                            ],
                          ],
                        ),
                      ),
                    ),
                    Container(
                      padding: EdgeInsets.fromLTRB(
                        12,
                        10,
                        12,
                        10 + media.padding.bottom,
                      ),
                      decoration: BoxDecoration(
                        border: Border(top: BorderSide(color: colors.border)),
                      ),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          if (_found != null) ...[
                            FutureBuilder<List<api.ProjectChoice>>(
                              future: _projects,
                              builder: (context, snapshot) {
                                final projects =
                                    snapshot.data ??
                                    const <api.ProjectChoice>[];
                                final label = _to.isEmpty
                                    ? 'Global'
                                    : projects
                                          .firstWhere((p) => p.value == _to)
                                          .label;
                                return Row(
                                  children: [
                                    Text(
                                      'Install to',
                                      style: TextStyle(
                                        color: colors.textMuted,
                                        fontSize: 12,
                                      ),
                                    ),
                                    const SizedBox(width: 8),
                                    SizedBox(
                                      width: 180,
                                      child: _SkillControl(
                                        onPressed: _busy
                                            ? null
                                            : () => _pickPlace(projects),
                                        child: Row(
                                          children: [
                                            Expanded(child: Text(label)),
                                            const Icon(
                                              Icons.keyboard_arrow_down,
                                              size: 16,
                                            ),
                                          ],
                                        ),
                                      ),
                                    ),
                                  ],
                                );
                              },
                            ),
                            const SizedBox(height: 8),
                          ],
                          Wrap(
                            alignment: WrapAlignment.end,
                            spacing: 8,
                            runSpacing: 8,
                            children: [
                              _SkillControl(
                                onPressed: _busy
                                    ? null
                                    : () => Navigator.pop(context),
                                child: const Text('Cancel'),
                              ),
                              _SkillControl(
                                primary: true,
                                onPressed:
                                    _busy ||
                                        chosen == null ||
                                        _previewSource != _source.text.trim()
                                    ? null
                                    : _install,
                                child: Text(_to.isEmpty ? 'Install globally' : 'Install'),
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
        ),
      ),
    );
  }
}

// The mock has no separate active paint: a pressed control keeps its hover paint.
class _SkillControl extends StatefulWidget {
  const _SkillControl({
    required this.onPressed,
    required this.child,
    this.primary = false,
    this.border = true,
    this.selected = false,
  });
  final VoidCallback? onPressed;
  final Widget child;
  final bool primary;
  final bool border;
  final bool selected;
  @override
  State<_SkillControl> createState() => _SkillControlState();
}

class _SkillControlState extends State<_SkillControl> {
  bool _hover = false, _focus = false, _pressed = false;
  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final enabled = widget.onPressed != null;
    final hot = enabled && (_hover || _focus || _pressed || widget.selected);
    return Opacity(
      opacity: enabled
          ? widget.primary && hot
                ? .88
                : 1
          : .45,
      child: FocusableActionDetector(
        enabled: enabled,
        mouseCursor: enabled
            ? SystemMouseCursors.click
            : SystemMouseCursors.basic,
        onShowFocusHighlight: (v) => setState(() => _focus = v),
        onShowHoverHighlight: (v) => setState(() => _hover = v),
        shortcuts: const {
          SingleActivator(LogicalKeyboardKey.enter): ActivateIntent(),
          SingleActivator(LogicalKeyboardKey.space): ActivateIntent(),
        },
        actions: {
          ActivateIntent: CallbackAction<ActivateIntent>(
            onInvoke: (_) {
              widget.onPressed?.call();
              return null;
            },
          ),
        },
        child: Semantics(
          button: true,
          enabled: enabled,
          child: GestureDetector(
            onTap: widget.onPressed,
            onTapDown: enabled ? (_) => setState(() => _pressed = true) : null,
            onTapUp: (_) => setState(() => _pressed = false),
            onTapCancel: () => setState(() => _pressed = false),
            child: AnimatedContainer(
              duration: phoneMotionDuration(context, 120),
              curve: const Cubic(.25, .1, .25, 1),
              constraints: const BoxConstraints(minHeight: 44, minWidth: 44),
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
              decoration: BoxDecoration(
                color: widget.primary
                    ? colors.textPrimary
                    : hot
                    ? colors.hover
                    : Colors.transparent,
                borderRadius: BorderRadius.circular(8),
                border: Border.all(
                  color: _focus
                      ? colors.textMuted
                      : widget.primary
                      ? colors.textPrimary
                      : widget.border
                      ? colors.border
                      : Colors.transparent,
                ),
              ),
              child: IconTheme(
                data: IconThemeData(
                  color: widget.primary ? colors.canvas : colors.textPrimary,
                ),
                child: DefaultTextStyle.merge(
                  style: TextStyle(
                    color: widget.primary ? colors.canvas : colors.textPrimary,
                    fontSize: 14,
                    fontWeight: FontWeight.w400,
                    letterSpacing: 0,
                  ),
                  child: widget.child,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
