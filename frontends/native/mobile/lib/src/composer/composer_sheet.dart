import 'dart:async';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';

import '../action_feedback.dart';
import '../bridge.dart';
import '../color_tokens.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import '../settings/phone_preferences.dart';
import 'choice_page.dart';
import 'advanced_model_settings_page.dart';
import 'saved_files_page.dart';

/// Opens the "+" sheet for a chat, laid out as the web's composer sheet: Media and
/// Files attach a file, and the rows show the chat's access, agent, model, effort
/// and project. Each row opens its list inside the sheet, and picks are saved
/// through the bridge, then the runtime is read back.
Future<void> showComposerSheet(
  BuildContext context, {
  required KantoBridge bridge,
  required String machineId,
  required int chatId,
  required void Function(api.AttachmentInfo file) onAttached,
  required String speed,
  required void Function(String speed) onSpeed,
  bool initialAccess = false,
  String? projectLabel,
  bool projectLocked = false,
}) {
  return showPhoneSheet<void>(
    context: context,
    milliseconds: 280,
    reverseMilliseconds: 280,
    curve: phoneDrawerEase,
    backgroundColor: Colors.transparent,
    barrierColor: Colors.black.withValues(alpha: 0.3),
    builder: (_) => ComposerSheet(
      bridge: bridge,
      machineId: machineId,
      chatId: chatId,
      onAttached: onAttached,
      speed: speed,
      onSpeed: onSpeed,
      initialAccess: initialAccess,
      projectLabel: projectLabel,
      projectLocked: projectLocked,
    ),
  );
}

enum _Read { agents, models, projects, runtime, context }

/// The effort row that saves the chat's agent default, as the web's effort list has it.
const _agentDefaultEffort = '__agent_default__';

/// The Speed menu's row that clears the chat's override, as the web's Speed menu has it.
const _modelDefaultSpeed = '__model_default__';

class ComposerSheet extends StatefulWidget {
  const ComposerSheet({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.chatId,
    required this.onAttached,
    required this.speed,
    required this.onSpeed,
    this.initialAccess = false,
    this.projectLabel,
    this.projectLocked = false,
    this.pickFiles = _pickFiles,
  });

  final KantoBridge bridge;
  final String machineId;
  final int chatId;
  final void Function(api.AttachmentInfo file) onAttached;

  /// The chat's speed when the sheet opened, and the callback that keeps it.
  final String speed;
  final void Function(String speed) onSpeed;
  final bool initialAccess;
  final String? projectLabel;
  final bool projectLocked;
  final Future<List<PickedComposerAttachment>> Function(FileType type)
  pickFiles;

  static Future<List<PickedComposerAttachment>> _pickFiles(
    FileType type,
  ) async {
    final files = await FilePicker.pickFiles(type: type);
    return [
      for (final file in files)
        (
          name: file.name,
          read: () {
            final path = file.path;
            if (path == null) throw StateError('Missing file path');
            return File(path).readAsBytes();
          },
        ),
    ];
  }

  @override
  State<ComposerSheet> createState() => _ComposerSheetState();
}

typedef PickedComposerAttachment = ({
  String name,
  Future<List<int>> Function() read,
});

class _ComposerSheetState extends State<ComposerSheet> {
  List<api.AgentChoice>? _agents;
  List<api.ProviderModels>? _models;
  List<api.ProjectChoice>? _projects;
  StreamSubscription<List<api.ProviderModels>>? _modelUpdates;
  api.ChatRuntime? _runtime;
  bool _runtimeLoaded = false;
  api.ContextUsage? _context;
  final _toast = ComposerActionToast();
  final _reads = <_Read, Object>{};
  final _retries = <_Read, Timer>{};
  int _resource = 0;
  bool _uploading = false;
  late String? _projectLabel = widget.projectLabel;
  String? _projectDirectoryId;

  /// The list or placeholder page that replaces the main page, if one is open.
  Widget? _page;
  bool _modelsOpen = false;

  /// The speed the sheet shows; the chat keeps the same value.
  late String _speed = widget.speed;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(ComposerSheet oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge == widget.bridge &&
        oldWidget.machineId == widget.machineId &&
        oldWidget.chatId == widget.chatId) {
      return;
    }
    _resource++;
    _toast.clear();
    _page = null;
    _modelsOpen = false;
    _agents = null;
    _models = null;
    _projects = null;
    _runtime = null;
    _runtimeLoaded = false;
    _context = null;
    _uploading = false;
    _projectLabel = widget.projectLabel;
    _projectDirectoryId = null;
    _speed = widget.speed;
    _load();
  }

  @override
  void dispose() {
    unawaited(_modelUpdates?.cancel());
    for (final timer in _retries.values) {
      timer.cancel();
    }
    _toast.clear();
    super.dispose();
  }

  void _read<T>(
    _Read kind,
    Future<T> Function() load,
    ValueChanged<T> apply, {
    int delay = 0,
  }) {
    final token = Object();
    final resource = _resource;
    _reads[kind] = token;
    _retries.remove(kind)?.cancel();
    bool current() => mounted && resource == _resource && _reads[kind] == token;

    Future<void> attempt(int delay) async {
      if (!current()) return;
      late final T value;
      try {
        value = await load();
      } catch (_) {
        if (current()) {
          _retries[kind] = Timer(Duration(milliseconds: delay), () {
            _retries.remove(kind);
            unawaited(attempt(delay < 8000 ? delay * 2 : delay));
          });
        }
        return;
      }
      if (current()) apply(value);
    }

    if (delay == 0) {
      unawaited(attempt(500));
    } else {
      _retries[kind] = Timer(Duration(milliseconds: delay), () {
        _retries.remove(kind);
        unawaited(attempt(delay * 2));
      });
    }
  }

  void _load() {
    final bridge = widget.bridge;
    final machineId = widget.machineId;
    _read(
      _Read.agents,
      () => bridge.agents(machineId),
      (agents) => setState(() => _agents = agents),
    );
    unawaited(_modelUpdates?.cancel());
    final resource = _resource;
    _modelUpdates = bridge
        .watchProviderAccountChanges(machineId, () async {
          try {
            return await bridge.modelMenu(machineId);
          } catch (_) {
            if (mounted && resource == _resource) {
              _read(
                _Read.models,
                () => bridge.modelMenu(machineId),
                (models) => setState(() => _models = models),
                delay: 500,
              );
            }
            rethrow;
          }
        })
        .listen((models) {
          if (mounted && resource == _resource) {
            _reads.remove(_Read.models);
            _retries.remove(_Read.models)?.cancel();
            setState(() => _models = models);
          }
        });
    _read(
      _Read.projects,
      () => bridge.projects(machineId),
      (projects) => setState(() => _projects = projects),
    );
    _refresh();
  }

  /// Reads the summary back after a save, independently of the write.
  void _refresh() {
    final bridge = widget.bridge;
    final machineId = widget.machineId;
    final chatId = widget.chatId;
    _read(_Read.runtime, () => bridge.chatRuntime(machineId, chatId), (
      runtime,
    ) {
      final openAccess =
          !_runtimeLoaded && widget.initialAccess && _page == null;
      setState(() {
        _runtime = runtime;
        _projectDirectoryId = runtime?.project?.directoryId;
        _runtimeLoaded = true;
      });
      if (openAccess) _openAccess();
    });
    _read(
      _Read.context,
      () => bridge.contextUsage(machineId, chatId),
      (usage) => setState(() => _context = usage),
    );
  }

  api.ChatRuntime _requireRuntime() {
    final runtime = _runtime;
    if (runtime == null) {
      throw StateError('This chat has no model yet. Pick one first.');
    }
    return runtime;
  }

  Future<void> _saveRuntime(
    api.ChatRuntime next, {
    api.PhoneModelSelection_Direct? modelSelection,
  }) async {
    final resource = _resource;
    await widget.bridge.saveChatRuntime(
      widget.machineId,
      widget.chatId,
      agentId: next.agentId,
      providerId: next.providerId,
      modelId: next.modelId,
      effort: next.effort,
      modelSelection: modelSelection,
    );
    if (!mounted || resource != _resource) return;
    // Keep confirmed choices usable even if reading them back takes a retry.
    setState(() => _runtime = next);
    if (modelSelection != null) _setSpeed('default');
    _refresh();
  }

  void _back() => setState(() {
    _page = null;
    _modelsOpen = false;
  });

  void _openPage<T>({
    required String title,
    required String failureText,
    required List<ChoiceItem<T>> items,
    required T? selected,
    required Future<void> Function(T value) onPick,
    bool searchable = false,
    bool semiboldLabels = false,
    bool accessOptions = false,
  }) {
    _toast.clear();
    setState(() {
      _page = ChoicePage<T>(
        key: ValueKey('page-$title'),
        title: title,
        failureText: failureText,
        items: items,
        selected: selected,
        searchable: searchable,
        semiboldLabels: semiboldLabels,
        accessOptions: accessOptions,
        onPick: onPick,
        onBack: _back,
      );
    });
  }

  void _openAccess() => _openPage<api.AccessChoice>(
    title: 'Access',
    failureText: "Couldn't change the access. Try again.",
    accessOptions: true,
    items: [
      for (final option in widget.bridge.accessOptions)
        ChoiceItem(
          value: option.choice,
          label: option.title,
          detail: option.choice == api.AccessChoice.workspaceWrite
              ? 'Edits and runs commands in the project.'
              : option.hint,
        ),
    ],
    selected: _runtime?.access ?? api.AccessChoice.workspaceWrite,
    onPick: (access) async {
      final resource = _resource;
      await widget.bridge.saveChatAccess(
        widget.machineId,
        widget.chatId,
        access,
      );
      if (!mounted || resource != _resource) return;
      if (_runtime case final current?) {
        setState(
          () => _runtime = api.ChatRuntime(
            agentId: current.agentId,
            providerId: current.providerId,
            modelId: current.modelId,
            effort: current.effort,
            access: access,
          ),
        );
      }
      _refresh();
    },
  );

  void _openAgents(List<api.AgentChoice> agents) => _openPage<String>(
    title: 'Agent',
    failureText: "Couldn't change the agent. Try again.",
    searchable: true,
    items: [
      for (final agent in agents)
        if (agent.isMainAgent) ChoiceItem(value: agent.id, label: agent.name),
    ],
    selected: _runtime?.agentId,
    onPick: (agentId) async {
      final current = _requireRuntime();
      // Choosing an agent takes that agent's default effort, as the web does.
      final agent = agents.firstWhere((a) => a.id == agentId);
      await _saveRuntime(
        api.ChatRuntime(
          agentId: agentId,
          providerId: current.providerId,
          modelId: current.modelId,
          effort: agent.defaultEffort,
          access: current.access,
          modelSelection: current.modelSelection,
          project: current.project,
        ),
      );
    },
  );

  /// The Speed row's value: the chat's speed, or the model default when none is set.
  String _speedLabel(api.ModelChoice? model) {
    for (final variant in model?.speedVariants ?? const <api.SpeedChoice>[]) {
      if (variant.key == _speed) return variant.label;
    }
    return 'Default';
  }

  void _openSpeeds(api.ModelChoice model) {
    _openPage<String>(
      title: 'Speed',
      failureText: "Couldn't change the speed. Try again.",
      items: [
        const ChoiceItem(value: _modelDefaultSpeed, label: 'Use model default'),
        for (final variant in model.speedVariants)
          if (variant.key != 'default')
            ChoiceItem(value: variant.key, label: variant.label),
      ],
      selected: _speed == 'default' ? _modelDefaultSpeed : _speed,
      onPick: (value) async {
        _setSpeed(value == _modelDefaultSpeed ? 'default' : value);
      },
    );
  }

  void _setSpeed(String value) {
    setState(() => _speed = value);
    widget.onSpeed(value);
  }

  Widget _modelPage(List<api.ProviderModels> models, api.PhoneModelSelection? selection) {
    final favorites = PhonePreferencesScope.maybeOf(context)?.modelFavorites ??
        const <api.PhoneModelSelection>[];
    final items = [
      for (final entry in models)
        for (final model in entry.models)
          ChoiceItem<api.PhoneModelSelection>(
            value: entry.select(model),
            label: model.label,
            detail: entry.accountLabel,
            provider: entry.providerId,
            logoSvg: entry.logoSvg,
          ),
    ];
    return ChoicePage<api.PhoneModelSelection>(
      key: const ValueKey('page-Model'),
      title: 'Model',
      failureText: "Couldn't change the model. Try again.",
      searchable: true,
      onBack: _back,
      items: [
        ...items.where((item) => favorites.contains(item.value)),
        ...items.where((item) => !favorites.contains(item.value)),
      ],
      selected: selection,
      onPick: (choice) async {
        if (choice is! api.PhoneModelSelection_Direct) return;
        final current = _requireRuntime();
        await _saveRuntime(
          api.ChatRuntime(
            agentId: current.agentId,
            providerId: choice.providerId,
            modelId: choice.modelId,
            modelSelection: choice,
            effort: current.effort,
            access: current.access,
            project: current.project,
          ),
          modelSelection: choice,
        );
      },
    );
  }

  void _openEfforts(api.ModelChoice model) {
    final runtime = _runtime;
    final agent = _agentById(_agents, runtime?.agentId);
    final agentDefault = agent?.defaultEffort;
    _openPage<String>(
      title: 'Effort',
      failureText: "Couldn't change the effort. Try again.",
      searchable: true,
      semiboldLabels: true,
      items: [
        if (agentDefault != null)
          ChoiceItem(
            value: _agentDefaultEffort,
            label: 'Use agent default',
            detail: agent?.defaultEffortLabel,
          ),
        for (final option in model.efforts)
          ChoiceItem(value: option.key, label: option.label),
      ],
      selected: runtime?.effort,
      onPick: (effort) async {
        final current = _requireRuntime();
        await _saveRuntime(
          api.ChatRuntime(
            agentId: current.agentId,
            providerId: current.providerId,
            modelId: current.modelId,
            effort: effort == _agentDefaultEffort ? agentDefault! : effort,
            access: current.access,
            modelSelection: current.modelSelection,
            project: current.project,
          ),
        );
      },
    );
  }

  void _openProjects(List<api.ProjectChoice> projects) => _openPage<String>(
    title: 'Project',
    failureText: "Couldn't change the project. Try again.",
    searchable: true,
    items: [
      const ChoiceItem(
        value: '',
        label: 'Auto',
        detail: 'A private working folder for this chat',
      ),
      for (final project in projects)
        ChoiceItem(value: project.value, label: project.label),
    ],
    selected: null,
    onPick: (value) async {
      final resource = _resource;
      await widget.bridge.openProject(widget.machineId, widget.chatId, value);
      if (mounted && resource == _resource) {
        setState(() {
          final project = value.isEmpty
              ? null
              : projects.firstWhere((project) => project.value == value);
          _projectLabel = project?.label;
          _projectDirectoryId = project?.directoryId;
        });
      }
    },
  );

  void _openSaved() {
    _toast.clear();
    final directoryId = _projectDirectoryId;
    final projects = _projects;
    if (directoryId == null && projects != null && !widget.projectLocked) {
      _openProjects(projects);
      return;
    }
    setState(() {
      _page = SavedFilesPage(
        bridge: widget.bridge,
        machineId: widget.machineId,
        directoryId: directoryId,
        onBack: _back,
      );
    });
  }

  void _openAdvanced(api.PhoneModelSelection_Direct selection) {
    _toast.clear();
    setState(() {
      _page = AdvancedModelSettingsPage(
        key: const ValueKey('page-advanced-model-settings'),
        bridge: widget.bridge,
        machineId: widget.machineId,
        model: selection,
        chatId: widget.chatId > 0 ? widget.chatId : null,
        onBack: _back,
      );
    });
  }

  /// Picks a file (Media or Files), uploads it into the chat, and closes the sheet.
  Future<void> _attach({bool media = false}) async {
    if (_uploading) return;
    _toast.clear();
    setState(() => _uploading = true);
    final resource = _resource;
    final bridge = widget.bridge;
    final machineId = widget.machineId;
    final chatId = widget.chatId;
    final onAttached = widget.onAttached;
    bool current() => mounted && resource == _resource;
    bool checkTarget() {
      if (!mounted) return false;
      if (resource != _resource) {
        throw machineId != widget.machineId || !identical(bridge, widget.bridge)
            ? StaleAction.machine
            : StaleAction.draft;
      }
      return true;
    }
    try {
      final picked = await widget.pickFiles(
        media ? FileType.media : FileType.any,
      );
      if (picked.isEmpty) return;
      for (final file in picked) {
        if (!checkTarget()) return;
        final bytes = await file.read();
        if (!checkTarget()) return;
        final info = await bridge.uploadAttachment(
          machineId,
          chatId,
          file.name,
          contentTypeFor(file.name),
          bytes,
        );
        if (mounted) checkTarget();
        onAttached(info);
      }
      if (mounted &&
          resource == _resource &&
          _page == null &&
          ModalRoute.of(context)?.isCurrent != false) {
        Navigator.of(context).pop();
      }
    } catch (error) {
      final stale = StaleAction.messageFor(error);
      if (mounted &&
          (resource == _resource || stale != null) &&
          _page == null &&
          ModalRoute.of(context)?.isCurrent != false) {
        _toast.show(context, stale ?? "Couldn't add the file. Choose it again.");
      }
    } finally {
      if (current()) setState(() => _uploading = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final room =
        MediaQuery.sizeOf(context).height -
        MediaQuery.viewInsetsOf(context).bottom;
    final height = room * 0.82;
    final agents = _agents;
    final models = _models;
    final projects = _projects;
    final runtime = _runtime;
    final catalogModel = models == null || runtime == null
        ? null
        : _catalogModel(models, runtime);
    final model = catalogModel?.$2;
    final selection = runtime?.modelSelection ?? catalogModel?.$1;
    final body =
        (_modelsOpen && models != null ? _modelPage(models, selection) : _page) ??
        _MainPage(
          colors: colors,
          runtime: runtime,
          runtimeLoaded: _runtimeLoaded,
          accessLabel: !_runtimeLoaded
              ? ''
              : widget.bridge
                  .accessOption(runtime?.access ?? api.AccessChoice.workspaceWrite)
                  .title,
          agentName: _agentById(agents, runtime?.agentId)?.name,
          modelLabel: model?.label ?? runtime?.modelId,
          efforts: model?.efforts ?? const [],
          showNoEffort:
              _runtimeLoaded &&
              models != null &&
              (model == null || model.efforts.isEmpty),
          usage: _context,
          uploading: _uploading,
          onMedia: () => _attach(media: true),
          onFiles: () => _attach(),
          onSaved: _openSaved,
          onAccess: _runtimeLoaded ? _openAccess : null,
          onAgent: agents == null || !_runtimeLoaded
              ? null
              : () => _openAgents(agents),
          onModel: models == null || !_runtimeLoaded
              ? null
              : () => setState(() => _modelsOpen = true),
          onEffort: model == null || model.efforts.isEmpty
              ? null
              : () => _openEfforts(model),
          speedVariants: model?.speedVariants ?? const [],
          speedValue: _speedLabel(model),
          onSpeed: model == null || model.speedVariants.length < 2
              ? null
              : () => _openSpeeds(model),
          onProject: widget.projectLocked || _uploading || projects == null
              ? null
              : () => _openProjects(projects),
          projectLabel: _projectLabel ?? 'Auto',
          onAdvanced: selection is api.PhoneModelSelection_Direct
              ? () => _openAdvanced(selection)
              : null,
        );
    return Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
      child: PopScope(
        canPop: _page == null && !_modelsOpen,
        onPopInvokedWithResult: (didPop, _) {
          if (!didPop) _back();
        },
        child: AnimatedSize(
          duration: phoneMotionDuration(context, 280),
          curve: phoneDrawerEase,
          alignment: Alignment.bottomCenter,
          child: Container(
            constraints: BoxConstraints(maxHeight: height),
            decoration: BoxDecoration(
              color: colors.content,
              borderRadius: const BorderRadius.vertical(
                top: Radius.circular(26),
              ),
            ),
            padding: EdgeInsets.fromLTRB(
              16,
              10,
              16,
              12 + MediaQuery.paddingOf(context).bottom,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Container(
                  width: 40,
                  height: 4,
                  decoration: BoxDecoration(
                    color: colors.border,
                    borderRadius: BorderRadius.circular(2),
                  ),
                ),
                const SizedBox(height: 12),
                Flexible(
                  child: SingleChildScrollView(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [body],
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// The sheet's main page: the actions, the runtime rows and the footer.
class _MainPage extends StatelessWidget {
  const _MainPage({
    required this.colors,
    required this.runtime,
    required this.runtimeLoaded,
    required this.accessLabel,
    required this.agentName,
    required this.modelLabel,
    required this.efforts,
    required this.showNoEffort,
    required this.usage,
    required this.uploading,
    required this.onMedia,
    required this.onFiles,
    required this.onSaved,
    required this.onAccess,
    required this.onAgent,
    required this.onModel,
    required this.onEffort,
    required this.speedVariants,
    required this.speedValue,
    required this.onSpeed,
    required this.onProject,
    required this.onAdvanced,
    required this.projectLabel,
  });

  final KantoColors colors;
  final api.ChatRuntime? runtime;
  final bool runtimeLoaded;
  final String accessLabel;
  final String? agentName;
  final String? modelLabel;
  final List<api.EffortOption> efforts;
  final bool showNoEffort;
  final api.ContextUsage? usage;
  final bool uploading;
  final VoidCallback onMedia;
  final VoidCallback onFiles;
  final VoidCallback onSaved;
  final VoidCallback? onAccess;
  final VoidCallback? onAgent;
  final VoidCallback? onModel;
  final VoidCallback? onEffort;
  final List<api.SpeedChoice> speedVariants;
  final String speedValue;
  final VoidCallback? onSpeed;
  final VoidCallback? onProject;
  final VoidCallback? onAdvanced;
  final String projectLabel;

  @override
  Widget build(BuildContext context) {
    final effortValue = !runtimeLoaded
        ? ''
        : runtime == null
        ? 'Default'
        : efforts.isEmpty
        ? 'Default'
        : _effortLabel(efforts, runtime!.effort);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            _ActionCell(
              icon: Icons.image_outlined,
              label: 'Media',
              onTap: uploading ? null : onMedia,
            ),
            const SizedBox(width: 8),
            _ActionCell(
              icon: Icons.folder_outlined,
              label: 'Files',
              onTap: uploading ? null : onFiles,
            ),
            const SizedBox(width: 8),
            _ActionCell(
              icon: Icons.folder_outlined,
              label: 'Saved',
              onTap: uploading ? null : onSaved,
            ),
          ],
        ),
        const SizedBox(height: 10),
        Divider(height: 1, color: colors.border),
        _RuntimeRow(label: 'Access', value: accessLabel, onTap: onAccess),
        _RuntimeRow(
          label: 'Agent',
          value: agentName ?? (onAgent == null ? '' : 'Agent'),
          onTap: onAgent,
        ),
        _RuntimeRow(
          label: 'Model',
          value: (modelLabel == null || modelLabel!.isEmpty)
              ? (onModel == null ? '' : 'Default')
              : modelLabel!,
          onTap: onModel,
        ),
        _RuntimeRow(label: 'Effort', value: effortValue, onTap: onEffort),
        if (speedVariants.length > 1)
          _RuntimeRow(label: 'Speed', value: speedValue, onTap: onSpeed),
        if (showNoEffort)
          Padding(
            padding: const EdgeInsets.only(left: 4, top: 2, bottom: 4),
            child: Text(
              'This model has no effort setting.',
              style: TextStyle(color: colors.textMuted, fontSize: 12),
            ),
          ),
        _RuntimeRow(label: 'Project', value: projectLabel, onTap: onProject),
        _RuntimeRow(
          label: 'Advanced model settings',
          value: '',
          onTap: onAdvanced,
          chevronDown: true,
        ),
        Divider(height: 18, color: colors.border),
        Row(
          children: [
            _Footer(
              label: 'CONTEXT',
              value: _contextValue(usage),
              colors: colors,
            ),
            const Spacer(),
            _Footer(
              label: 'COST',
              value: _costValue(usage),
              colors: colors,
              alignEnd: true,
            ),
          ],
        ),
      ],
    );
  }
}

class _ActionCell extends StatelessWidget {
  const _ActionCell({this.icon, required this.label, required this.onTap});

  final IconData? icon;
  final String label;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Expanded(
      child: Material(
        color: colors.raised,
        borderRadius: BorderRadius.circular(14),
        child: InkWell(
          borderRadius: BorderRadius.circular(14),
          onTap: onTap,
          child: SizedBox(
            height: 48,
            child: Row(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                if (icon != null) ...[
                  Icon(icon, size: 18, color: colors.textPrimary),
                  const SizedBox(width: 6),
                ],
                Flexible(
                  child: Text(
                    label,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      color: colors.textPrimary,
                      fontSize: 14,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// A row whose current value sits in a grey pill with a chevron.
class _RuntimeRow extends StatelessWidget {
  const _RuntimeRow({
    required this.label,
    required this.value,
    required this.onTap,
    this.chevronDown = false,
  });

  final String label;
  final String value;
  final VoidCallback? onTap;
  final bool chevronDown;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final enabled = onTap != null;
    final muted = enabled ? colors.textPrimary : colors.textMuted;
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(12),
      child: SizedBox(
        height: 48,
        child: Row(
          children: [
            Expanded(
              child: Text(
                label,
                style: TextStyle(
                  color: muted,
                  fontSize: 14,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
            if (value.isNotEmpty)
              Container(
                height: 36,
                constraints: BoxConstraints(
                  maxWidth: MediaQuery.sizeOf(context).width * 0.56,
                ),
                padding: const EdgeInsets.symmetric(horizontal: 8),
                decoration: BoxDecoration(
                  color: colors.raised,
                  borderRadius: BorderRadius.circular(18),
                ),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Flexible(
                      child: Text(
                        value,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(color: muted, fontSize: 12),
                      ),
                    ),
                    const SizedBox(width: 4),
                    Icon(
                      Icons.keyboard_arrow_down_rounded,
                      size: 16,
                      color: colors.textMuted,
                    ),
                  ],
                ),
              )
            else if (chevronDown)
              Icon(
                Icons.keyboard_arrow_down_rounded,
                size: 20,
                color: colors.textMuted,
              ),
          ],
        ),
      ),
    );
  }
}

class _Footer extends StatelessWidget {
  const _Footer({
    required this.label,
    required this.value,
    required this.colors,
    this.alignEnd = false,
  });

  final String label;
  final String value;
  final KantoColors colors;
  final bool alignEnd;

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: alignEnd
          ? CrossAxisAlignment.end
          : CrossAxisAlignment.start,
      children: [
        Text(
          label,
          style: TextStyle(
            color: colors.textMuted,
            fontSize: 10,
            letterSpacing: 0.6,
          ),
        ),
        const SizedBox(height: 2),
        Text(value, style: TextStyle(color: colors.textPrimary, fontSize: 13)),
      ],
    );
  }
}

api.AgentChoice? _agentById(List<api.AgentChoice>? agents, String? id) {
  if (agents == null || id == null) return null;
  for (final agent in agents) {
    if (agent.id == id) return agent;
  }
  return null;
}

(api.PhoneModelSelection_Direct, api.ModelChoice)? _catalogModel(
  List<api.ProviderModels> models,
  api.ChatRuntime runtime,
) {
  final selection = runtime.modelSelection;
  if (selection is api.PhoneModelSelection_PoolAlias) return null;
  (api.PhoneModelSelection_Direct, api.ModelChoice)? match;
  for (final entry in models) {
    if (entry.providerId != runtime.providerId) continue;
    for (final model in entry.models) {
      if (model.id != runtime.modelId) continue;
      final candidate = entry.select(model);
      if (selection != null) {
        if (candidate == selection) return (candidate, model);
      } else {
        // Legacy chats have no pin. An ambiguous label is not a selection.
        if (match != null) return null;
        match = (candidate, model);
      }
    }
  }
  return match;
}

String _effortLabel(List<api.EffortOption> efforts, String key) {
  for (final option in efforts) {
    if (option.key == key) return option.label;
  }
  return key;
}

/// The footer's context figure: input tokens over the window, in thousands.
String _contextValue(api.ContextUsage? usage) {
  if (usage == null) return '— / —';
  final used = _thousands(usage.usedTokens.toInt());
  final window = usage.contextWindow == null
      ? '—'
      : _thousands(usage.contextWindow!.toInt());
  return '$used / $window';
}

String _thousands(int tokens) => '${(tokens / 1000).toStringAsFixed(1)}K';

/// The footer's cost: the sum of the priced parts, in dollars.
String _costValue(api.ContextUsage? usage) {
  if (usage == null || usage.cost == null) return '—';
  return '\$${usage.cost!.toStringAsFixed(4)}';
}

/// The content type a picked file is uploaded with, from its extension.
String contentTypeFor(String name) {
  final dot = name.lastIndexOf('.');
  final ext = dot < 0 ? '' : name.substring(dot + 1).toLowerCase();
  return switch (ext) {
    'png' => 'image/png',
    'jpg' || 'jpeg' => 'image/jpeg',
    'gif' => 'image/gif',
    'webp' => 'image/webp',
    'mp4' => 'video/mp4',
    'mov' => 'video/quicktime',
    'pdf' => 'application/pdf',
    'txt' || 'md' || 'rs' || 'dart' => 'text/plain',
    'json' => 'application/json',
    _ => 'application/octet-stream',
  };
}
