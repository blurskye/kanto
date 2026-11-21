import 'dart:async';

import 'package:flutter/material.dart';

import 'phone_settings_dropdown.dart';

import '../avatar_picture.dart';
import '../bridge.dart';
import '../rust/api.dart' as api;
import 'phone_settings_shell.dart';
import 'phone_settings_detail.dart' show SettingsRead;
import 'phone_preferences.dart';
import 'settings_widgets.dart';
import 'agent_avatar.dart';

class AgentEditorPage extends StatefulWidget {
  const AgentEditorPage({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.id,
  });
  final KantoBridge bridge;
  final String machineId;
  final String id;

  @override
  State<AgentEditorPage> createState() => _AgentEditorPageState();
}

class _AgentEditorPageState extends State<AgentEditorPage> {
  api.AgentEditor? _saved;
  final _editor = SettingsRead<api.AgentEditor>();
  api.PhoneModelSelection? _selection;
  StreamSubscription<void>? _modelUpdates;
  final _models = SettingsRead<List<api.ProviderModels>>();
  final _toolRules = SettingsRead<List<api.ToolRuleRow>>();
  final _feedback = PhoneSettingsFeedback();
  int _resource = 0;
  Set<String>? _tools;
  String _icon = 'agent';
  final _name = TextEditingController(),
      _description = TextEditingController(),
      _instructions = TextEditingController();
  bool _main = false, _subagent = true, _saving = false;
  String _provider = '', _model = '', _thinking = '', _section = 'General';
  String? _pictureError;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(AgentEditorPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId ||
        oldWidget.id != widget.id) {
      _resource++;
      _feedback.clear();
      _saved = null;
      _name.clear();
      _section = 'General';
      _saving = false;
      _pictureError = null;
      _models.cancel(clear: true);
      _toolRules.cancel(clear: true);
      _load();
    }
  }

  @override
  void dispose() {
    _editor.cancel();
    _modelUpdates?.cancel();
    _models.cancel();
    _toolRules.cancel();
    _name.dispose();
    _description.dispose();
    _instructions.dispose();
    super.dispose();
  }

  void _load() {
    final bridge = widget.bridge;
    final machineId = widget.machineId;
    final id = widget.id;
    _editor.load(() => bridge.loadAgentEditor(machineId, id), () {
      final value = _editor.value!;
      setState(() {
        _saved = value;
        _name.text = value.name;
        _description.text = value.description;
        _instructions.text = value.instructions;
        _main = value.main;
        _subagent = value.subagent;
        _selection = value.modelSelection;
        _provider = value.provider;
        _model = value.model;
        _thinking = value.thinking;
        _icon = value.icon;
        _tools = value.tools?.toSet();
      });
    });
    _modelUpdates?.cancel();
    _modelUpdates = bridge
        .watchProviderAccountChanges(
          machineId,
          () => _models.load(
            () => bridge.modelMenu(machineId),
            () => setState(() {}),
          ),
        )
        .listen((_) {});
    _toolRules.load(() => bridge.toolRules(machineId), () => setState(() {}));
  }

  void _editDraft(VoidCallback edit) {
    _feedback.clear();
    setState(edit);
  }

  bool get _dirty {
    final saved = _saved;
    if (saved == null) return false;
    final tools = _tools;
    final savedTools = saved.tools?.toSet();
    return _name.text != saved.name ||
        _description.text != saved.description ||
        _instructions.text != saved.instructions ||
        _main != saved.main ||
        _subagent != saved.subagent ||
        _selection != saved.modelSelection ||
        _provider != saved.provider ||
        _model != saved.model ||
        _thinking != saved.thinking ||
        _icon != saved.icon ||
        (tools == null) != (savedTools == null) ||
        (tools != null &&
            savedTools != null &&
            (tools.length != savedTools.length ||
                !tools.containsAll(savedTools)));
  }

  Future<void> _close() async {
    if (_saving) return;
    if (_section != 'General') {
      setState(() => _section = 'General');
      return;
    }
    if (_dirty) {
      final resource = _resource;
      final discard = await showModalBottomSheet<bool>(
        context: context,
        useSafeArea: true,
        showDragHandle: true,
        backgroundColor: phoneSettingsBackground(context),
        builder: (context) => Padding(
          padding: const EdgeInsets.fromLTRB(12, 0, 12, 16),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const Text(
                'Discard your changes?',
                style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
              ),
              const SizedBox(height: 16),
              FilledButton(
                onPressed: () => Navigator.of(context).pop(true),
                child: const Text('Discard'),
              ),
              TextButton(
                onPressed: () => Navigator.of(context).pop(false),
                child: const Text('Keep editing'),
              ),
            ],
          ),
        ),
      );
      if (discard != true || !mounted || resource != _resource) return;
    }
    if (mounted) Navigator.of(context).pop();
  }

  Future<void> _actions() async {
    _feedback.clear();
    final resource = _resource;
    final action = await showModalBottomSheet<String>(
      context: context,
      useSafeArea: true,
      showDragHandle: true,
      backgroundColor: phoneSettingsBackground(context),
      builder: (context) => Padding(
        padding: const EdgeInsets.fromLTRB(12, 0, 12, 16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            const Text(
              'Agent actions',
              style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
            ),
            const SizedBox(height: 16),
            OutlinedButton(
              onPressed: () => Navigator.of(context).pop('duplicate'),
              child: const Text('Duplicate'),
            ),
            const SizedBox(height: 8),
            OutlinedButton(
              onPressed: () => Navigator.of(context).pop('delete'),
              child: const Text('Delete'),
            ),
            TextButton(
              onPressed: () => Navigator.of(context).pop(),
              child: const Text('Cancel'),
            ),
          ],
        ),
      ),
    );
    if (!mounted || resource != _resource) return;
    if (action == 'duplicate') await _duplicate();
    if (action == 'delete') await _delete();
  }

  Future<void> _write(Future<void> Function() action) async {
    if (_saving || _saved == null) return;
    final resource = _resource;
    final finish = _feedback.begin(context);
    setState(() => _saving = true);
    try {
      await action();
    } catch (_) {
      if (mounted && resource == _resource) {
        setState(() => _saving = false);
        finish("Couldn't save. Try again.");
      }
      return;
    }
    if (mounted && resource == _resource) Navigator.of(context).pop(true);
  }

  Future<void> _save({bool delete = false}) => _write(
    () => widget.bridge.saveAgentEditor(
      widget.machineId,
      api.AgentEditor(
        revision: _saved!.revision,
        id: widget.id,
        name: _name.text,
        main: _main,
        subagent: _subagent,
        description: _description.text,
        provider: _provider,
        model: _model,
        thinking: _thinking,
        instructions: _instructions.text,
        icon: _icon,
        tools: _tools?.toList(),
        modelSelection: _selection,
        modelReadiness: _saved!.modelReadiness,
        tail: _saved!.tail,
      ),
      delete: delete,
    ),
  );

  Future<void> _pickAvatar() async {
    _editDraft(() => _pictureError = null);
    final resource = _resource;
    try {
      final picture = await pickAvatarPicture();
      if (mounted && resource == _resource && picture != null) {
        _editDraft(() => _icon = picture);
      }
    } catch (_) {
      if (mounted && resource == _resource) {
        setState(() => _pictureError = 'Choose an image file.');
      }
    }
  }

  Future<void> _duplicate() => _write(
    () => widget.bridge.duplicateAgent(
      widget.machineId,
      widget.id,
      _saved!.revision,
    ),
  );

  Future<void> _delete() async {
    final resource = _resource;
    final confirmed = await showModalBottomSheet<bool>(
      context: context,
      useSafeArea: true,
      showDragHandle: true,
      builder: (context) => Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Delete ${_name.text}?', style: const TextStyle(fontSize: 16)),
            const SizedBox(height: 12),
            const Text('Existing chats are not deleted.'),
            const SizedBox(height: 12),
            FilledButton(
              onPressed: () => Navigator.of(context).pop(true),
              child: const Text('Delete'),
            ),
            TextButton(
              onPressed: () => Navigator.of(context).pop(false),
              child: const Text('Cancel'),
            ),
          ],
        ),
      ),
    );
    if (confirmed == true && mounted && resource == _resource) {
      await _save(delete: true);
    }
  }

  @override
  Widget build(BuildContext context) {
    final modelChoices = {
      for (final account in _models.value ?? const <api.ProviderModels>[])
        for (final model in account.models)
          account.select(model): (account, model),
    };
    final selection = _selection;
    final efforts =
        modelChoices[selection]?.$2.efforts.map((e) => e.key) ??
        const <String>[];
    return PopScope(
      canPop: !_saving && !_dirty && _section == 'General',
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _close();
      },
      child: Scaffold(
        backgroundColor: phoneSettingsBackground(context),
        appBar: AppBar(
          backgroundColor: phoneSettingsBackground(context),
          leadingWidth: 80,
          leading: TextButton(
            onPressed: _saving ? null : _close,
            child: const Text('Cancel'),
          ),
          title: Text(
            _name.text.trim().isEmpty ? 'New agent' : _name.text,
            style: const TextStyle(fontSize: 15),
          ),
          centerTitle: true,
          actions: [
            TextButton(
              onPressed:
                  _saving || _saved == null || (widget.id.isNotEmpty && !_dirty)
                  ? null
                  : () => _save(),
              child: Text(_saving ? 'Saving…' : 'Save'),
            ),
          ],
        ),
        body: SafeArea(
          child: ListView(
            padding: const EdgeInsets.all(12),
            children: [
              if (_saved != null) ...[
                if (_section != 'General')
                  Padding(
                    padding: const EdgeInsets.only(bottom: 16),
                    child: Row(
                      children: [
                        TextButton.icon(
                          onPressed: () => setState(() => _section = 'General'),
                          icon: const Icon(Icons.arrow_back, size: 18),
                          label: const Text('Sections'),
                        ),
                        const SizedBox(width: 8),
                        Text(
                          _section,
                          style: const TextStyle(
                            fontSize: 14,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ],
                    ),
                  ),
                if (_section == 'General') ...[
                  const SizedBox(height: 12),
                  Center(
                    child: AgentAvatar(
                      name: _name.text,
                      icon: _icon,
                      radius: 28,
                    ),
                  ),
                  if (_pictureError != null)
                    Center(
                      child: Text(
                        _pictureError!,
                        style: TextStyle(
                          color: Theme.of(context).colorScheme.error,
                        ),
                      ),
                    ),
                  const SizedBox(height: 8),
                  TextButton(
                    onPressed: _saving ? null : _pickAvatar,
                    child: const Text('Change avatar'),
                  ),
                  if (_icon != 'agent')
                    TextButton(
                      onPressed: _saving
                          ? null
                          : () => _editDraft(() {
                              _icon = 'agent';
                              _pictureError = null;
                            }),
                      child: const Text('Remove avatar'),
                    ),
                  const SizedBox(height: 12),
                  TextField(
                    controller: _name,
                    enabled: !_saving,
                    onChanged: (_) => _editDraft(() {}),
                    decoration: const InputDecoration(
                      labelText: 'Name',
                      hintText: 'Reviewer',
                      border: OutlineInputBorder(),
                    ),
                  ),
                  const SizedBox(height: 16),
                  PhoneSettingsCard(
                    children: [
                      SettingsSwitchRow(
                        title: 'Use in chats',
                        note: 'Pick it in the composer',
                        value: _main,
                        onChanged: _saving
                            ? null
                            : (v) => _editDraft(() => _main = v),
                      ),
                      SettingsSwitchRow(
                        title: 'Use as a subagent',
                        note: 'Other agents can hand it work',
                        value: _subagent,
                        onChanged: _saving
                            ? null
                            : (v) => _editDraft(() => _subagent = v),
                      ),
                    ],
                  ),
                  if (_subagent) ...[
                    const SizedBox(height: 16),
                    TextField(
                      controller: _description,
                      onChanged: (_) => _editDraft(() {}),
                      enabled: !_saving,
                      minLines: 3,
                      maxLines: 6,
                      decoration: const InputDecoration(
                        labelText: 'When to use it',
                        hintText: 'Reviews code after a change',
                        border: OutlineInputBorder(),
                      ),
                    ),
                  ],
                  const SizedBox(height: 22),
                  PhoneSettingsCard(
                    children: [
                      for (final section in ['Model', 'Tools', 'Instructions'])
                        SettingsRow(
                          label: section,
                          onTap: () => setState(() => _section = section),
                        ),
                    ],
                  ),
                  if (widget.id.isNotEmpty) ...[
                    const SizedBox(height: 16),
                    OutlinedButton.icon(
                      onPressed: _saving ? null : _actions,
                      icon: const Icon(Icons.more_horiz, size: 18),
                      label: const Text('More actions'),
                    ),
                  ],
                ],
                if (_section == 'Tools') ...[
                  PhoneSettingsCard(
                    children: [
                      SettingsSwitchRow(
                        title: 'All tools',
                        value: _tools == null,
                        onChanged: _saving
                            ? null
                            : (all) => _editDraft(
                                () => _tools = all ? null : <String>{},
                              ),
                      ),
                      if (_tools != null)
                        for (final tool in {
                          ...?(_toolRules.value?.map((t) => t.tool)),
                          ..._tools!,
                        })
                          SettingsSwitchRow(
                            title: tool,
                            value: _tools!.contains(tool),
                            onChanged: _saving
                                ? null
                                : (enabled) => _editDraft(() {
                                    if (enabled) {
                                      _tools!.add(tool);
                                    } else {
                                      _tools!.remove(tool);
                                    }
                                  }),
                          ),
                    ],
                  ),
                  const SettingsNote('Tool permissions still apply.'),
                ],
                if (_section == 'Instructions')
                  TextField(
                    controller: _instructions,
                    onChanged: (_) => _editDraft(() {}),
                    enabled: !_saving,
                    minLines: 10,
                    maxLines: 20,
                    decoration: const InputDecoration(
                      labelText: 'Instructions',
                      hintText: 'You review code. Report bugs first.',
                      border: OutlineInputBorder(),
                    ),
                  ),
                if (_section == 'Model') ...[
                  if (!_subagent)
                    const SettingsNote(
                      'In chats, the model picker chooses the model.',
                    ),
                  PhoneSettingsDropdown<Object>(
                    key: ValueKey(selection),
                    searchable: true,
                    initialValue: selection ?? '',
                    decoration: const InputDecoration(
                      labelText: 'Model',
                      border: OutlineInputBorder(),
                    ),
                    items: [
                      if (!modelChoices.containsKey(_selection))
                        DropdownMenuItem(
                          value: selection ?? '',
                          enabled: false,
                          child: Text(
                            selection is api.PhoneModelSelection_PoolAlias
                                ? selection.aliasId
                                : _model.isEmpty
                                ? 'Choose a model'
                                : 'Saved model',
                          ),
                        ),
                      for (final MapEntry(key: pin, value: (account, model))
                          in modelChoices.entries)
                        DropdownMenuItem(
                          value: pin,
                          child: Text(
                            model.label.trim().isEmpty
                                ? 'Saved model'
                                : '${model.label} · ${account.accountLabel}',
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                    ],
                    onChanged: _saving || modelChoices.isEmpty
                        ? null
                        : (value) {
                            if (value is! api.PhoneModelSelection_Direct) {
                              return;
                            }
                            _editDraft(() {
                              _selection = value;
                              _provider = value.providerId;
                              _model = value.modelId;
                              _thinking = '';
                            });
                          },
                  ),
                  const SizedBox(height: 12),
                  PhoneSettingsDropdown<String>(
                    key: ValueKey('$_provider/$_model/$_thinking'),
                    initialValue: _thinking,
                    decoration: const InputDecoration(
                      labelText: 'Thinking',
                      border: OutlineInputBorder(),
                    ),
                    items: [
                      for (final effort in {'', _thinking, ...efforts})
                        DropdownMenuItem(
                          value: effort,
                          child: Text(effort.isEmpty ? 'Default' : effort),
                        ),
                    ],
                    onChanged: _saving
                        ? null
                        : (v) => _editDraft(() => _thinking = v!),
                  ),
                ],
              ],
            ],
          ),
        ),
      ),
    );
  }
}
