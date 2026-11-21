import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import '../avatar_picture.dart';
import '../bot_avatar.dart';
import '../bridge.dart';
import '../color_tokens.dart';
import '../composer/choice_page.dart' show ComposerActionToast;
import '../dashboard/dashboard_style.dart';
import '../icons.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import '../settings/phone_settings_detail.dart' show PhoneSettingsSwitch;

Future<bool?> showBotPage(
  BuildContext context, {
  required KantoBridge bridge,
  required String machineId,
  api.BotInfo? bot,
}) => showGeneralDialog<bool>(
  context: context,
  barrierDismissible: false,
  barrierColor: const Color(0x80000000),
  transitionDuration: phoneMotionDuration(context, 140),
  transitionBuilder: (context, animation, _, child) => FadeTransition(
    opacity: CurvedAnimation(parent: animation, curve: Curves.easeOut),
    child: child,
  ),
  pageBuilder: (context, _, _) =>
      BotPage(bridge: bridge, machineId: machineId, bot: bot),
);

class BotPage extends StatefulWidget {
  const BotPage({
    super.key,
    required this.bridge,
    required this.machineId,
    this.bot,
    this.pickImage,
  });
  final KantoBridge bridge;
  final String machineId;
  final api.BotInfo? bot;
  final AvatarImagePicker? pickImage;
  @override
  State<BotPage> createState() => _BotPageState();
}

class _BotPageState extends State<BotPage> {
  late final _name = TextEditingController(text: widget.bot?.name ?? '');
  late final _instructions = TextEditingController(
    text: widget.bot?.instructions ?? '',
  );
  List<api.AgentChoice>? _agents;
  List<api.BotInfo>? _bots;
  List<api.ProviderModels>? _providers;
  late String? _agent = widget.bot?.agentId;
  late String? _model = _originalModel;
  String? get _originalModel => widget.bot == null
      ? null
      : '${widget.bot!.provider}\n${widget.bot!.model}';
  StreamSubscription<void>? _choices;
  late String _effort = widget.bot?.effort ?? '';
  api.BotProjects get _projects =>
      widget.bot?.projects ?? const api.BotProjects.chosen(grants: []);
  List<String> get _secrets => widget.bot?.secrets ?? const [];
  late Set<String> _savedAsks = widget.bot?.askFirst.toSet() ?? {'commands'};
  late Set<String> _asks = {..._savedAsks};
  late api.BotEngine _engine = widget.bot?.engine ?? const api.BotEngine.host();
  List<api.ProjectChoice> _directories = const [];
  StreamSubscription<List<api.ProjectChoice>>? _projectChoices;
  late String _icon = widget.bot?.icon ?? '';
  late String _avatarSeed = widget.bot?.avatarSeed ?? '';
  bool _pictureBusy = false;
  String? _pictureError;
  bool _busy = false;
  bool _saved = false;
  final _toast = ComposerActionToast();
  Timer? _readRetry;
  int _resource = 0;

  @override
  void initState() {
    super.initState();
    _watchChoices();
    _watchProjects();
  }

  @override
  void didUpdateWidget(covariant BotPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    final changedBot =
        oldWidget.machineId != widget.machineId ||
        oldWidget.bot?.id != widget.bot?.id;
    if (!changedBot && identical(oldWidget.bridge, widget.bridge)) return;
    _readRetry?.cancel();
    unawaited(_choices?.cancel());
    _toast.clear();
    _busy = false;
    _pictureBusy = false;
    _agents = null;
    _bots = null;
    _providers = null;
    if (changedBot) {
      final bot = widget.bot;
      _name.text = bot?.name ?? '';
      _instructions.text = bot?.instructions ?? '';
      _agent = bot?.agentId;
      _model = bot == null ? null : '${bot.provider}\n${bot.model}';
      _effort = bot?.effort ?? '';
      _savedAsks = bot?.askFirst.toSet() ?? {'commands'};
      _asks = {..._savedAsks};
      _engine = bot?.engine ?? const api.BotEngine.host();
      _icon = bot?.icon ?? '';
      _avatarSeed = bot?.avatarSeed ?? '';
      _pictureError = null;
      _saved = false;
    }
    _resource++;
    _watchChoices();
    _watchProjects();
  }

  void _watchProjects() {
    unawaited(_projectChoices?.cancel());
    _directories = const [];
    if (_projects case api.BotProjects_Chosen(:final grants)
        when grants.isNotEmpty) {
      final resource = _resource;
      _projectChoices = widget.bridge.watchBotProjects(widget.machineId).listen(
        (directories) {
          if (_current(resource)) setState(() => _directories = directories);
        },
      );
    }
  }

  bool _current(int resource) => mounted && resource == _resource;

  Future<void> _load(
    int resource,
    int delay, {
    bool refreshChoices = false,
  }) async {
    if (!_current(resource)) return;
    _readRetry?.cancel();
    final bridge = widget.bridge;
    final machine = widget.machineId;

    Future<void> read<T>(
      Future<T> Function(String) fetch,
      ValueChanged<T> keep,
    ) async {
      try {
        final value = await fetch(machine);
        if (_current(resource)) setState(() => keep(value));
      } catch (_) {
        // Keep what was already read and retry only the missing choices.
      }
    }

    await Future.wait([
      // Keep the saved agent's name even when it is off. The picker decides
      // which agents can be chosen.
      if (refreshChoices || _agents == null)
        read(bridge.agents, (value) => _agents = value),
      if (refreshChoices || _providers == null)
        read(bridge.modelMenu, (value) => _providers = value),
      if (_bots == null) read(bridge.listBots, (value) => _bots = value),
    ]);
    if (_current(resource) &&
        (_agents == null || _providers == null || _bots == null)) {
      _readRetry = Timer(Duration(seconds: delay), () {
        unawaited(_load(resource, delay < 16 ? delay * 2 : 30));
      });
    }
  }

  void _editDraft(VoidCallback edit) {
    _toast.clear();
    setState(edit);
  }

  void _watchChoices() {
    final resource = _resource;
    final machineId = widget.machineId;
    final bridge = widget.bridge;
    _choices = bridge
        .watchProviderAccountChanges(
          machineId,
          () => _load(resource, 1, refreshChoices: true),
          also: {api.PhoneChangeDomain.pools},
        )
        .listen((_) {});
  }

  @override
  void dispose() {
    _readRetry?.cancel();
    _toast.clear();
    _choices?.cancel();
    _projectChoices?.cancel();
    _name.dispose();
    _instructions.dispose();
    super.dispose();
  }

  bool get _hasPicture =>
      _icon.length <= 16 * 1024 &&
      (_icon.startsWith('data:image/jpeg;base64,') ||
          _icon.startsWith('data:image/png;base64,'));

  bool get _dirty =>
      _icon != (widget.bot?.icon ?? '') ||
      _avatarSeed != (widget.bot?.avatarSeed ?? '') ||
      _name.text != (widget.bot?.name ?? '') ||
      _instructions.text != (widget.bot?.instructions ?? '') ||
      _agent != widget.bot?.agentId ||
      _model !=
          (widget.bot == null
              ? null
              : '${widget.bot!.provider}\n${widget.bot!.model}') ||
      _effort != (widget.bot?.effort ?? '') ||
      !setEquals(_asks, _savedAsks) ||
      _engine != (widget.bot?.engine ?? const api.BotEngine.host());

  Future<void> _close() async {
    if (_busy) return;
    final discard =
        !_dirty ||
        await showDialog<bool>(
              context: context,
              builder: (context) => AlertDialog(
                title: const Text('Discard changes?'),
                content: const Text('Your edits to this bot will be lost.'),
                actions: [
                  TextButton(
                    onPressed: () => Navigator.pop(context, false),
                    child: const Text('Cancel'),
                  ),
                  TextButton(
                    onPressed: () => Navigator.pop(context, true),
                    child: const Text('Discard'),
                  ),
                ],
              ),
            ) ==
            true;
    if (discard && mounted) {
      setState(() => _saved = true);
      Navigator.pop(context);
    }
  }

  Future<void> _pickPicture() async {
    if (_busy || _pictureBusy) return;
    final resource = _resource;
    _editDraft(() {
      _pictureBusy = true;
      _pictureError = null;
    });
    try {
      final picture = await pickAvatarPicture(picker: widget.pickImage);
      if (_current(resource) && picture != null) {
        setState(() => _icon = picture);
      }
    } catch (_) {
      if (_current(resource)) {
        setState(() => _pictureError = 'Choose an image file.');
      }
    } finally {
      if (_current(resource)) setState(() => _pictureBusy = false);
    }
  }

  bool get _nameTaken =>
      _bots?.any(
        (bot) =>
            bot.id != widget.bot?.id &&
            bot.name.toLowerCase() == _name.text.trim().toLowerCase(),
      ) ??
      false;

  bool get _agentOff =>
      _agent != null &&
      _agents != null &&
      !_agents!.any((agent) => agent.id == _agent && agent.isMainAgent);

  bool get _validDraft =>
      _name.text.trim().isNotEmpty &&
      _name.text.trim().runes.length <= 64 &&
      utf8.encode(_instructions.text).length <= 16384 &&
      _agent != null;

  Future<void> _save() async {
    if (_busy ||
        _pictureBusy ||
        _bots == null ||
        _agents == null ||
        _nameTaken ||
        (widget.bot == null && _agentOff) ||
        !_validDraft) {
      return;
    }
    final resource = _resource;
    _toast.clear();
    setState(() => _busy = true);
    try {
      final model = _model?.split('\n');
      await widget.bridge.saveBot(
        widget.machineId,
        api.BotInfo(
          id: widget.bot?.id ?? '',
          name: _name.text.trim(),
          icon: _icon,
          avatarSeed: _avatarSeed,
          instructions: _instructions.text,
          agentId: _agent!,
          modelSelection: _model == _originalModel
              ? widget.bot?.modelSelection
              : null,
          provider: model?.first ?? '',
          model: model?.last ?? '',
          effort: _effort,
          engine: _engine,
          askFirst: widget.bot != null && setEquals(_asks, _savedAsks)
              ? widget.bot!.askFirst
              : _asks.toList(),
          secrets: _secrets,
          projects: _projects,
          revision: widget.bot?.revision ?? 0,
        ),
      );
      if (mounted && _current(resource)) {
        setState(() => _saved = true);
        Navigator.pop(context, true);
      }
    } catch (_) {
      if (mounted && _current(resource)) {
        _toast.show(
          context,
          "Couldn't save the bot. Try again.",
          bottomOffset: 64,
        );
      }
    } finally {
      if (_current(resource)) setState(() => _busy = false);
    }
  }

  void _setInternetAccess(bool network) {
    setState(() {
      _engine = switch (_engine) {
        api.BotEngine_Sandbox() => api.BotEngine.sandbox(network: network),
        api.BotEngine_Container(:final image) => api.BotEngine.container(
          image: image,
          network: network,
        ),
        _ => _engine,
      };
    });
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final internetAccess = switch (_engine) {
      api.BotEngine_Sandbox(:final network) ||
      api.BotEngine_Container(:final network) => network,
      _ => null,
    };
    final scopeRows = widget.bridge.botScopeRows(
      _projects,
      _secrets,
      _directories,
    );
    final models = {
      for (final provider in _providers ?? <api.ProviderModels>[])
        for (final model in provider.models)
          '${provider.providerId}\n${model.id}': model,
    };
    final agents = {
      for (final agent in _agents ?? <api.AgentChoice>[])
        if (agent.isMainAgent || agent.id == _agent) agent.id: agent.name,
    };
    if (_agent != null) agents.putIfAbsent(_agent!, () => _agent!);
    final variants = models[_model]?.efforts ?? [];
    final efforts = {
      '': 'Model default',
      for (final effort in variants) effort.key: effort.label,
    };
    efforts.putIfAbsent(_effort, () => _effort);
    final canSave =
        !_busy &&
        !_pictureBusy &&
        _bots != null &&
        _agents != null &&
        !_nameTaken &&
        (widget.bot != null || !_agentOff) &&
        _validDraft;
    final buttonStyle = ButtonStyle(
      textStyle: WidgetStatePropertyAll(pdText(colors.textPrimary, size: 12.6)),
      minimumSize: const WidgetStatePropertyAll(Size(44, 44)),
      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      padding: const WidgetStatePropertyAll(
        EdgeInsets.symmetric(horizontal: 10.8),
      ),
      shape: WidgetStatePropertyAll(
        RoundedRectangleBorder(borderRadius: BorderRadius.circular(7.2)),
      ),
      mouseCursor: WidgetStateProperty.resolveWith(
        (states) => states.contains(WidgetState.disabled)
            ? SystemMouseCursors.basic
            : SystemMouseCursors.click,
      ),
      animationDuration: Duration.zero,
      overlayColor: WidgetStateProperty.resolveWith(
        (states) =>
            states.contains(WidgetState.hovered) ||
                states.contains(WidgetState.pressed)
            ? colors.hover
            : Colors.transparent,
      ),
    );
    return PopScope(
      canPop: _saved || (!_dirty && !_busy),
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _close();
      },
      child: Scaffold(
        backgroundColor: Colors.transparent,
        body: Stack(
          children: [
            Positioned.fill(
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: _busy ? null : _close,
              ),
            ),
            SafeArea(
              child: Align(
                alignment: Alignment.bottomCenter,
                child: FractionallySizedBox(
                  heightFactor: .9,
                  child: Material(
                    color: colors.panel,
                    shape: RoundedRectangleBorder(
                      borderRadius: const BorderRadius.vertical(
                        top: Radius.circular(14.4),
                      ),
                      side: BorderSide(color: colors.border),
                    ),
                    clipBehavior: Clip.antiAlias,
                    child: Column(
                      children: [
                        Padding(
                          padding: const EdgeInsets.fromLTRB(
                            16.2,
                            12.6,
                            12.6,
                            9,
                          ),
                          child: Row(
                            children: [
                              Expanded(
                                child: Semantics(
                                  header: true,
                                  child: Text(
                                    widget.bot?.name ?? 'New bot',
                                    style: pdText(
                                      colors.textPrimary,
                                      size: 13.5,
                                      weight: FontWeight.w600,
                                    ),
                                  ),
                                ),
                              ),
                              IconButton(
                                tooltip: 'Close',
                                onPressed: _busy ? null : _close,
                                style: ButtonStyle(
                                  minimumSize: const WidgetStatePropertyAll(
                                    Size(44, 44),
                                  ),
                                  tapTargetSize:
                                      MaterialTapTargetSize.shrinkWrap,
                                  shape: WidgetStatePropertyAll(
                                    RoundedRectangleBorder(
                                      borderRadius: BorderRadius.circular(7.2),
                                    ),
                                  ),
                                  foregroundColor:
                                      WidgetStateProperty.resolveWith(
                                        (states) =>
                                            states.contains(
                                                  WidgetState.hovered,
                                                ) ||
                                                states.contains(
                                                  WidgetState.pressed,
                                                )
                                            ? colors.textPrimary
                                            : colors.textMuted,
                                      ),
                                  overlayColor: WidgetStatePropertyAll(
                                    colors.hover,
                                  ),
                                  mouseCursor: WidgetStatePropertyAll(
                                    _busy
                                        ? SystemMouseCursors.basic
                                        : SystemMouseCursors.click,
                                  ),
                                  animationDuration: Duration.zero,
                                ),
                                icon: const Icon(Icons.close, size: 14.4),
                              ),
                            ],
                          ),
                        ),
                        Expanded(
                          child: ListView(
                            padding: const EdgeInsets.all(10.8),
                            children: [
                              Padding(
                                padding: const EdgeInsets.only(
                                  top: 3.6,
                                  bottom: 21.6,
                                ),
                                child: Column(
                                  children: [
                                    SizedBox(
                                      width: 93.6,
                                      height: 93.6,
                                      child: Stack(
                                        clipBehavior: Clip.none,
                                        children: [
                                          Positioned.fill(
                                            child: TextButton(
                                              onPressed: _busy || _pictureBusy
                                                  ? null
                                                  : _pickPicture,
                                              style: ButtonStyle(
                                                padding:
                                                    const WidgetStatePropertyAll(
                                                      EdgeInsets.zero,
                                                    ),
                                                shape:
                                                    const WidgetStatePropertyAll(
                                                      CircleBorder(),
                                                    ),
                                                side: WidgetStatePropertyAll(
                                                  BorderSide(
                                                    color: colors.border,
                                                  ),
                                                ),
                                                overlayColor:
                                                    const WidgetStatePropertyAll(
                                                      Colors.transparent,
                                                    ),
                                                mouseCursor:
                                                    const WidgetStatePropertyAll(
                                                      SystemMouseCursors.click,
                                                    ),
                                                animationDuration:
                                                    phoneMotionDuration(
                                                      context,
                                                      120,
                                                    ),
                                              ),
                                              child: Semantics(
                                                label: 'Change avatar',
                                                child: ClipOval(
                                                  child: BotAvatar(
                                                    seed: _avatarSeed.isNotEmpty
                                                        ? _avatarSeed
                                                        : widget.bot == null
                                                        ? 'bot'
                                                        : faceSeed(widget.bot!),
                                                    picture: _icon,
                                                    size: _hasPicture
                                                        ? 93.6
                                                        : 57.6,
                                                  ),
                                                ),
                                              ),
                                            ),
                                          ),
                                          Positioned(
                                            bottom: -9.4,
                                            right: -9.4,
                                            child: _PictureBadge(
                                              label: 'Change avatar',
                                              onPressed: _busy || _pictureBusy
                                                  ? null
                                                  : _pickPicture,
                                              child: _pictureBusy
                                                  ? SizedBox.square(
                                                      dimension: 15.3,
                                                      child:
                                                          CircularProgressIndicator(
                                                            strokeWidth: 1.5,
                                                            color: colors
                                                                .textPrimary,
                                                          ),
                                                    )
                                                  : const Icon(
                                                      Icons
                                                          .photo_camera_outlined,
                                                      size: 17.1,
                                                    ),
                                            ),
                                          ),
                                          if (!_hasPicture)
                                            Positioned(
                                              bottom: -9.4,
                                              left: -9.4,
                                              child: _PictureBadge(
                                                label: 'New look',
                                                hover: true,
                                                onPressed: _busy || _pictureBusy
                                                    ? null
                                                    : () => _editDraft(() {
                                                        _avatarSeed =
                                                            List.generate(
                                                              16,
                                                              (
                                                                _,
                                                              ) => Random.secure()
                                                                  .nextInt(16)
                                                                  .toRadixString(
                                                                    16,
                                                                  ),
                                                            ).join();
                                                        _pictureError = null;
                                                      }),
                                                child: const Icon(
                                                  Icons.casino_outlined,
                                                  size: 15.3,
                                                ),
                                              ),
                                            ),
                                        ],
                                      ),
                                    ),
                                    if (_hasPicture)
                                      Padding(
                                        padding: const EdgeInsets.only(
                                          top: 3.6,
                                        ),
                                        child: TextButton(
                                          onPressed: _busy || _pictureBusy
                                              ? null
                                              : () => _editDraft(() {
                                                  _icon = '';
                                                  _pictureError = null;
                                                }),
                                          style: buttonStyle.copyWith(
                                            foregroundColor:
                                                WidgetStateProperty.resolveWith(
                                                  (states) =>
                                                      states.contains(
                                                            WidgetState.hovered,
                                                          ) ||
                                                          states.contains(
                                                            WidgetState.pressed,
                                                          )
                                                      ? colors.textPrimary
                                                      : colors.textSecondary,
                                                ),
                                            textStyle: WidgetStatePropertyAll(
                                              pdText(
                                                colors.textSecondary,
                                                size: 10.8,
                                              ),
                                            ),
                                            animationDuration:
                                                phoneMotionDuration(
                                                  context,
                                                  120,
                                                ),
                                          ),
                                          child: const Text('Remove picture'),
                                        ),
                                      ),
                                    if (_pictureError != null)
                                      Padding(
                                        padding: const EdgeInsets.only(
                                          top: 3.6,
                                        ),
                                        child: Text(
                                          _pictureError!,
                                          style: pdText(
                                            colors.danger,
                                            size: 10.8,
                                          ),
                                        ),
                                      ),
                                  ],
                                ),
                              ),
                              const SizedBox(height: 14.4),
                              _BotField(
                                label: 'Name',
                                child: TextField(
                                  controller: _name,
                                  enabled: !_busy,
                                  style: pdText(
                                    colors.textPrimary,
                                    size: 12.6,
                                    height: 1.5,
                                  ),
                                  onChanged: (_) => _editDraft(() {}),
                                  decoration: _decoration(
                                    colors,
                                    hint: 'Researcher',
                                  ),
                                ),
                              ),
                              const SizedBox(height: 14.4),
                              _BotPicker(
                                label: 'Agent',
                                placeholder: 'Choose an agent',
                                value: _agent,
                                options: agents,
                                disabled: {if (_agentOff) _agent!},
                                hints: {if (_agentOff) _agent!: 'Off'},
                                onChanged: _busy
                                    ? null
                                    : (value) =>
                                          _editDraft(() => _agent = value),
                              ),
                              const SizedBox(height: 14.4),
                              _BotPicker(
                                label: 'Model',
                                placeholder: 'Select…',
                                value: _model,
                                options: {
                                  for (final model in models.entries)
                                    model.key: model.value.label,
                                  if (_model != null &&
                                      !models.containsKey(_model))
                                    _model!: _model!.split('\n').last,
                                },
                                onChanged: _busy
                                    ? null
                                    : (value) => _editDraft(() {
                                        if (_model == value) return;
                                        _model = value;
                                        _effort = '';
                                      }),
                              ),
                              const SizedBox(height: 14.4),
                              _BotPicker(
                                label: 'Reasoning',
                                value: _effort,
                                options: efforts,
                                onChanged: _busy
                                    ? null
                                    : (value) =>
                                          _editDraft(() => _effort = value),
                              ),
                              const SizedBox(height: 14.4),
                              _BotField(
                                label: 'Instructions',
                                child: TextField(
                                  controller: _instructions,
                                  enabled: !_busy,
                                  style: pdText(
                                    colors.textPrimary,
                                    size: 12.6,
                                    height: 1.5,
                                  ),
                                  onChanged: (_) => _editDraft(() {}),
                                  minLines: 6,
                                  maxLines: 12,
                                  decoration: _decoration(
                                    colors,
                                    hint:
                                        'What this bot does and how it works.',
                                    multiline: true,
                                  ),
                                ),
                              ),
                              const SizedBox(height: 24),
                              if (_nameTaken || _agentOff) ...[
                                Text(
                                  _nameTaken
                                      ? 'That name is taken.'
                                      : 'This agent is off. Choose another.',
                                  style: pdText(colors.danger, size: 10.8),
                                ),
                                const SizedBox(height: 14.4),
                              ],
                              if (internetAccess != null) ...[
                                Container(
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 12,
                                  ),
                                  decoration: BoxDecoration(
                                    border: Border.all(
                                      color: colors.border,
                                    ),
                                    borderRadius: BorderRadius.circular(
                                      11,
                                    ),
                                  ),
                                  child: MergeSemantics(
                                    child: Row(
                                      children: [
                                        Expanded(
                                          child: Text(
                                            'Internet access',
                                            style: pdText(
                                              colors.textPrimary,
                                              size: 13,
                                            ),
                                          ),
                                        ),
                                        PhoneSettingsSwitch(
                                          value: internetAccess,
                                          onChanged: _busy
                                              ? null
                                              : _setInternetAccess,
                                        ),
                                      ],
                                    ),
                                  ),
                                ),
                                const SizedBox(height: 24),
                              ],
                              _AskFirstSection(
                                rows: scopeRows,
                                asks: _asks,
                                onChanged: _busy
                                    ? null
                                    : (key, ask) {
                                        _editDraft(
                                          () => ask
                                              ? _asks.add(key)
                                              : _asks.remove(key),
                                        );
                                      },
                              ),
                            ],
                          ),
                        ),
                        Container(
                          decoration: BoxDecoration(
                            border: Border(
                              top: BorderSide(color: colors.border),
                            ),
                          ),
                          padding: const EdgeInsets.symmetric(
                            horizontal: 10.8,
                            vertical: 9,
                          ),
                          child: Row(
                            mainAxisAlignment: MainAxisAlignment.end,
                            children: [
                              OutlinedButton(
                                style: buttonStyle,
                                onPressed: _busy ? null : _close,
                                child: const Text('Cancel'),
                              ),
                              const SizedBox(width: 7.2),
                              FilledButton(
                                style: buttonStyle.copyWith(
                                  backgroundColor:
                                      WidgetStateProperty.resolveWith(
                                        (states) =>
                                            states.contains(
                                              WidgetState.disabled,
                                            )
                                            ? colors.textPrimary.withValues(
                                                alpha: .45,
                                              )
                                            : states.contains(
                                                    WidgetState.hovered,
                                                  ) ||
                                                  states.contains(
                                                    WidgetState.pressed,
                                                  )
                                            ? colors.textPrimary.withValues(
                                                alpha: .88,
                                              )
                                            : colors.textPrimary,
                                      ),
                                  foregroundColor: WidgetStatePropertyAll(
                                    colors.textInverse,
                                  ),
                                  overlayColor: const WidgetStatePropertyAll(
                                    Colors.transparent,
                                  ),
                                ),
                                onPressed: canSave ? _save : null,
                                child: Text(
                                  _busy
                                      ? 'Saving…'
                                      : widget.bot == null
                                      ? 'Create bot'
                                      : 'Save',
                                ),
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
          ],
        ),
      ),
    );
  }
}

InputDecoration _decoration(
  KantoColors colors, {
  required String hint,
  bool multiline = false,
}) => InputDecoration(
  hintText: hint,
  hintStyle: pdText(colors.textMuted, size: 12.6, height: 1.5),
  filled: false,
  constraints: const BoxConstraints(minHeight: 44),
  contentPadding: EdgeInsets.symmetric(
    horizontal: 9,
    vertical: multiline ? 5.4 : 11.55,
  ),
  border: OutlineInputBorder(
    borderRadius: BorderRadius.circular(7.2),
    borderSide: BorderSide(color: colors.border),
  ),
  enabledBorder: OutlineInputBorder(
    borderRadius: BorderRadius.circular(7.2),
    borderSide: BorderSide(color: colors.border),
  ),
);

class _AskFirstSection extends StatelessWidget {
  const _AskFirstSection({
    required this.rows,
    required this.asks,
    required this.onChanged,
  });

  final List<api.BotScopeRow> rows;
  final Set<String> asks;
  final void Function(String key, bool ask)? onChanged;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text('Ask first', style: pdText(colors.textMuted, size: 11)),
        const SizedBox(height: 10),
        Container(
          decoration: BoxDecoration(
            color: colors.panel,
            border: Border.all(color: colors.border),
            borderRadius: BorderRadius.circular(11),
          ),
          child: Column(
            children: [
              for (final (index, row) in rows.indexed) ...[
                if (index > 0) Divider(height: 1, color: colors.border),
                Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 6,
                  ),
                  child: Row(
                    children: [
                      DefaultTextStyle(
                        style: TextStyle(color: colors.textMuted),
                        child: switch (row.key.split(':').first) {
                          'project' => const WebIcon.folder(size: 15),
                          'commands' => const WebIcon.phoneTerminal(size: 15),
                          'secret' => Icon(
                            Icons.key_outlined,
                            size: 15,
                            color: colors.textMuted,
                          ),
                          _ => const WebIcon.chat(size: 15),
                        },
                      ),
                      const SizedBox(width: 12),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              row.title,
                              style: pdText(
                                colors.textPrimary,
                                size: 13,
                                weight: FontWeight.w500,
                              ),
                            ),
                            Text(
                              row.meta,
                              style: pdText(
                                colors.textMuted,
                                size: 12,
                                height: 1.45,
                              ),
                            ),
                          ],
                        ),
                      ),
                      const SizedBox(width: 12),
                      Semantics(
                        container: true,
                        label: row.title,
                        child: Container(
                          key: ValueKey(row.key),
                          padding: const EdgeInsets.all(2),
                          decoration: BoxDecoration(
                            color: colors.canvas,
                            border: Border.all(color: colors.border),
                            borderRadius: BorderRadius.circular(8),
                          ),
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              for (final (ask, label) in [
                                (false, 'Allowed'),
                                (true, 'Ask first'),
                              ])
                                Semantics(
                                  selected: asks.contains(row.key) == ask,
                                  child: TextButton(
                                    onPressed: onChanged == null
                                        ? null
                                        : () => onChanged!(row.key, ask),
                                    style: TextButton.styleFrom(
                                      foregroundColor:
                                          asks.contains(row.key) == ask
                                          ? colors.textPrimary
                                          : colors.textMuted,
                                      backgroundColor:
                                          asks.contains(row.key) == ask
                                          ? colors.raised
                                          : Colors.transparent,
                                      overlayColor: colors.textPrimary,
                                      textStyle: pdText(
                                        colors.textPrimary,
                                        size: 12,
                                      ),
                                      minimumSize: const Size(0, 28),
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 10,
                                      ),
                                      tapTargetSize:
                                          MaterialTapTargetSize.shrinkWrap,
                                      shape: RoundedRectangleBorder(
                                        borderRadius: BorderRadius.circular(6),
                                      ),
                                      animationDuration: phoneMotionDuration(
                                        context,
                                        120,
                                      ),
                                    ),
                                    child: Text(label),
                                  ),
                                ),
                            ],
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ],
          ),
        ),
      ],
    );
  }
}

class _BotField extends StatelessWidget {
  const _BotField({required this.label, required this.child});
  final String label;
  final Widget child;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Text(
        label,
        style: pdText(
          KantoColors.of(context).textMuted,
          size: 10.8,
          height: 1.5,
        ),
      ),
      const SizedBox(height: 5.4),
      child,
    ],
  );
}

class _BotPicker extends StatelessWidget {
  const _BotPicker({
    required this.label,
    required this.value,
    required this.options,
    required this.onChanged,
    this.placeholder = '',
    this.disabled = const {},
    this.hints = const {},
  });
  final String label;
  final String? value;
  final Map<String, String> options;
  final ValueChanged<String>? onChanged;
  final String placeholder;
  final Set<String> disabled;
  final Map<String, String> hints;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return MenuAnchor(
      menuChildren: [
        for (final option in options.entries)
          MenuItemButton(
            onPressed: onChanged == null || disabled.contains(option.key)
                ? null
                : () => onChanged!(option.key),
            style: ButtonStyle(
              mouseCursor: WidgetStateProperty.resolveWith(
                (states) => states.contains(WidgetState.disabled)
                    ? SystemMouseCursors.basic
                    : SystemMouseCursors.click,
              ),
              animationDuration: Duration.zero,
              backgroundColor: WidgetStateProperty.resolveWith(
                (states) =>
                    states.contains(WidgetState.hovered) ||
                        states.contains(WidgetState.pressed) ||
                        states.contains(WidgetState.focused) ||
                        option.key == value
                    ? colors.hover
                    : Colors.transparent,
              ),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  option.value,
                  style: pdText(
                    disabled.contains(option.key)
                        ? colors.textMuted
                        : colors.textPrimary,
                    size: 12.6,
                  ),
                ),
                if (hints[option.key] case final hint?)
                  Text(hint, style: pdText(colors.textMuted, size: 10.8)),
              ],
            ),
          ),
      ],
      builder: (context, controller, _) {
        void toggle() =>
            controller.isOpen ? controller.close() : controller.open();
        return _BotField(
          label: label,
          child: OutlinedButton(
            onPressed: onChanged == null || options.isEmpty ? null : toggle,
            style: ButtonStyle(
              minimumSize: const WidgetStatePropertyAll(Size(44, 44)),
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              padding: const WidgetStatePropertyAll(
                EdgeInsets.symmetric(horizontal: 10.8),
              ),
              shape: WidgetStatePropertyAll(
                RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(7.2),
                ),
              ),
              side: WidgetStatePropertyAll(BorderSide(color: colors.border)),
              overlayColor: WidgetStatePropertyAll(colors.hover),
              mouseCursor: WidgetStatePropertyAll(
                onChanged == null || options.isEmpty
                    ? SystemMouseCursors.basic
                    : SystemMouseCursors.click,
              ),
              animationDuration: Duration.zero,
            ),
            child: Row(
              children: [
                Expanded(
                  child: Text(
                    options[value] ?? placeholder,
                    style: pdText(colors.textPrimary, size: 12.6),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                Glyph(DashGlyph.chevron, size: 14.4, color: colors.textPrimary),
              ],
            ),
          ),
        );
      },
    );
  }
}

class _PictureBadge extends StatefulWidget {
  const _PictureBadge({
    required this.label,
    required this.child,
    required this.onPressed,
    this.hover = false,
  });

  final String label;
  final Widget child;
  final VoidCallback? onPressed;
  final bool hover;

  @override
  State<_PictureBadge> createState() => _PictureBadgeState();
}

class _PictureBadgeState extends State<_PictureBadge> {
  final _states = WidgetStatesController();

  @override
  void dispose() {
    _states.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return IconButton(
      tooltip: widget.label,
      onPressed: widget.onPressed,
      statesController: _states,
      style: ButtonStyle(
        fixedSize: const WidgetStatePropertyAll(Size(44, 44)),
        padding: const WidgetStatePropertyAll(EdgeInsets.zero),
        foregroundColor: WidgetStatePropertyAll(colors.textPrimary),
        overlayColor: const WidgetStatePropertyAll(Colors.transparent),
        mouseCursor: const WidgetStatePropertyAll(SystemMouseCursors.click),
        animationDuration: phoneMotionDuration(context, 120),
      ),
      icon: ValueListenableBuilder<Set<WidgetState>>(
        valueListenable: _states,
        builder: (context, states, _) => AnimatedContainer(
          duration: phoneMotionDuration(context, 120),
          curve: const Cubic(.25, .1, .25, 1),
          width: 30.6,
          height: 30.6,
          decoration: BoxDecoration(
            color:
                widget.hover &&
                    (states.contains(WidgetState.hovered) ||
                        states.contains(WidgetState.pressed))
                ? colors.hover
                : colors.panel,
            shape: BoxShape.circle,
            border: Border.all(color: colors.raised, width: 2.7),
          ),
          alignment: Alignment.center,
          child: widget.child,
        ),
      ),
    );
  }
}
