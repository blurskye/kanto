import 'dart:async';

import 'package:flutter/material.dart';

import '../bridge.dart';
import '../chat/chat_screen.dart';
import '../chat/composer_choices.dart';
import '../chat/pending_sends.dart';
import '../chat/top_bar.dart';
import '../color_tokens.dart';
import '../dashboard/dashboard_screen.dart';
import '../pairing/pairing_screen.dart';
import '../rust/api.dart' as api;
import '../settings/machine_details.dart';
import '../settings/settings_form_dialog.dart';
import '../settings/notification_delivery.dart';
import '../settings/phone_preferences.dart';
import '../settings/settings_screen.dart';
import '../settings/schedules_page.dart';
import '../sidebar/drawer_shell.dart';
import '../sidebar/sidebar.dart';
import '../sidebar/sidebar_parts.dart' show drawerRow;
import '../sidebar/bot_page.dart';
import '../sidebar/chat_options.dart';
import '../sidebar/name_dialog.dart';

/// The phone's home: the chat card with the navigation drawer over it. The
/// drawer lists the runtime's chats; opening one, or starting a new chat, moves
/// the card to it. The runtime picker and pairing sit behind the drawer's
/// account circle, and the header's menu always opens the drawer.
class ChatsScreen extends StatefulWidget {
  const ChatsScreen({
    super.key,
    required this.bridge,
    required this.pendingSends,
  });

  final KantoBridge bridge;
  final PendingSends pendingSends;

  @override
  State<ChatsScreen> createState() => _ChatsScreenState();
}

/// The chat on the card, with the runtime it belongs to.
typedef _Current = ({String machineId, int id, String title});

enum _Read { machines, chats, bots, previews, attention }

class _ChatsScreenState extends State<ChatsScreen> {
  List<api.MachineSummary> _machines = const [];
  String? _machineId;
  List<api.ProjectGroup> _groups = const [];
  List<api.BotInfo> _bots = const [];
  List<api.LatestWords> _latest = const [];
  api.AttentionFeed? _attention;

  /// Chat id to the run going in it, from the list and then the machine's pushes.
  final Map<int, String> _running = {};

  /// One live subscription per paired machine.
  final Map<String, StreamSubscription<api.MachineUpdate>> _watches = {};

  final _readTokens = <_Read, Object>{};
  final _readRetries = <_Read, Timer>{};
  Timer? _reload;
  int _machineEpoch = 0;
  final Map<(String, int), String> _chatBots = {};
  String? _actionFeedback;
  Timer? _toastTimer;
  (String, String)? _projectDraft;
  bool _drawerOpen = false;
  _Current? _current;
  final Map<(String, int), ComposerChoices> _composerChoices = {};

  /// Never repeat an automatic create whose result may have been lost.
  final _startedFor = <String>{};
  bool _started = false;
  bool _startupRouteOpen = true;
  bool _restoreLastChat = true;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_started) return;
    _started = true;
    final preferences = PhonePreferencesScope.maybeOf(context);
    _start(preferences: preferences);
  }

  @override
  void dispose() {
    _reload?.cancel();
    _toastTimer?.cancel();
    for (final retry in _readRetries.values) {
      retry.cancel();
    }
    for (final watch in _watches.values) {
      unawaited(watch.cancel());
    }
    super.dispose();
  }

  /// Follows every paired machine's pushes: counts, runs starting and settling,
  /// and the link dropping. Nothing polls.
  void _watchMachines() {
    context.getInheritedWidgetOfExactType<NotificationDeliveryScope>()
        ?.notifier?.updateMachines(_machines);
    final ids = {for (final machine in _machines) machine.id};
    for (final id in [..._watches.keys]) {
      if (!ids.contains(id)) unawaited(_watches.remove(id)!.cancel());
    }
    for (final id in ids) {
      _watches[id] ??= widget.bridge
          .watchMachine(id)
          .listen((update) => _pushed(id, update), onError: (_) {});
    }
  }

  void _pushed(String machineId, api.MachineUpdate update) {
    if (!mounted) return;
    final current = machineId == _machineId;
    switch (update) {
      case api.MachineUpdate_AttentionChanged(:final count):
        if (!current) break;
        // The count shows at once; the rows behind the faces follow.
        setState(() {
          final rows = _attention?.rows ?? const <api.AttentionRow>[];
          _attention = api.AttentionFeed(rows: rows, count: count);
        });
        _reloadSoon();
      case api.MachineUpdate_RunChanged(
        :final runId,
        :final chatId,
        :final status,
      ):
        if (!current) break;
        final going = const {
          'queued',
          'running',
          'cancelling',
        }.contains(status);
        final known = _groups.any(
          (group) => group.chats.any((chat) => chat.id == chatId),
        );
        if (going != (_running[chatId] == runId)) {
          setState(() {
            if (going) {
              _running[chatId] = runId;
            } else {
              _running.remove(chatId);
            }
          });
        }
        if (!known || !going) _reloadSoon();
      case api.MachineUpdate_RunSettled(:final runId):
        if (!current) break;
        setState(() => _running.removeWhere((_, run) => run == runId));
        _reloadSoon();
      case api.MachineUpdate_DataChanged(
        machineId: final source,
        :final domain,
      ):
        if (current &&
            source == machineId &&
            (domain == api.PhoneChangeDomain.all ||
                domain == api.PhoneChangeDomain.sidebar)) {
          _reloadSoon();
        }
      case api.MachineUpdate_WorkersChanged():
      case api.MachineUpdate_Reconnecting():
        if (current) _reloadSoon();
      case api.MachineUpdate_Ended():
        unawaited(_watches.remove(machineId)?.cancel());
    }
  }

  /// A burst of pushes loads the lists once.
  void _reloadSoon() {
    _reload?.cancel();
    _reload = Timer(const Duration(milliseconds: 300), _load);
  }

  void _start({String? select, PhonePreferences? preferences}) {
    final epoch = _machineEpoch;
    _read(_Read.machines, widget.bridge.pairedMachines, (machines) {
      setState(() => _machines = machines);
      _watchMachines();
      final id =
          (epoch == _machineEpoch ? select : null) ??
          _machineId ??
          _defaultMachine(machines)?.id;
      if (select != null) {
        if (id != null) _selectMachine(id);
      } else {
        unawaited(_openStartup(id, preferences));
      }
    });
  }

  Future<void> _openStartup(String? id, PhonePreferences? preferences) async {
    if (preferences != null && !preferences.loaded) await preferences.load();
    if (!mounted) return;
    final destination =
        preferences?.value?.startupDestination ??
        api.PhoneStartupDestination.lastChat;
    if (id != null && _machineId == null) {
      setState(() => _machineId = id);
      switch (destination) {
        case api.PhoneStartupDestination.lastChat:
          break;
        case api.PhoneStartupDestination.newChat:
          _restoreLastChat = false;
          if (_startedFor.add(id)) await _newChat(null, startup: true);
        case api.PhoneStartupDestination.dashboard:
          _restoreLastChat = false;
          await _openDashboard();
      }
    }
    if (!mounted) return;
    _startupRouteOpen = false;
    _load();
  }

  void _read<T>(_Read kind, Future<T> Function() load, void Function(T) apply) {
    final token = Object();
    final epoch = _machineEpoch;
    _readTokens[kind] = token;
    _readRetries.remove(kind)?.cancel();
    bool current() =>
        mounted &&
        _readTokens[kind] == token &&
        (kind == _Read.machines || epoch == _machineEpoch);
    Future<void> attempt(int delay) async {
      late final T value;
      try {
        value = await load();
      } catch (_) {
        if (current()) {
          _readRetries[kind] = Timer(Duration(milliseconds: delay), () {
            _readRetries.remove(kind);
            unawaited(attempt(delay < 8000 ? delay * 2 : delay));
          });
        }
        return;
      }
      if (current()) apply(value);
    }

    unawaited(attempt(500));
  }

  static api.MachineSummary? _defaultMachine(
    List<api.MachineSummary> machines,
  ) {
    if (machines.isEmpty) return null;
    for (final machine in machines) {
      if (machine.isDefault) return machine;
    }
    return machines.first;
  }

  api.MachineSummary? get _machine {
    for (final machine in _machines) {
      if (machine.id == _machineId) return machine;
    }
    return null;
  }

  void _load() {
    final machineId = _machineId;
    if (machineId == null) return;
    _read(_Read.chats, () => widget.bridge.listChats(machineId), (groups) {
      setState(() {
        _groups = groups;
        _running
          ..clear()
          ..addAll({
            for (final group in groups)
              for (final chat in group.chats)
                if (chat.runningRunId != null) chat.id: chat.runningRunId!,
          });
      });
      if (_current == null && !_startupRouteOpen) {
        final remembered = _restoreLastChat
            ? PhonePreferencesScope.maybeOf(context)?.value?.lastChats
            : null;
        _restoreLastChat = false;
        _chooseStartChat(machineId, remembered);
      }
    });
    _read(_Read.bots, () => widget.bridge.listBots(machineId), (bots) {
      setState(() => _bots = bots);
    });
    _read(_Read.previews, () => widget.bridge.latestWords(machineId), (latest) {
      setState(() => _latest = latest);
    });
    _read(_Read.attention, () => widget.bridge.attentionList(machineId), (
      feed,
    ) {
      setState(() => _attention = feed);
    });
  }

  /// The authorized list validates the remembered chat on the selected machine.
  void _chooseStartChat(
    String machineId,
    List<api.RememberedChat>? remembered,
  ) {
    final chats = [for (final group in _groups) ...group.chats];
    for (final reference in remembered ?? const <api.RememberedChat>[]) {
      if (reference.machineId != machineId) continue;
      for (final chat in chats) {
        if (chat.id == reference.chatId) {
          _open(chat);
          return;
        }
      }
    }
    if (chats.isEmpty) {
      if (_startedFor.add(machineId)) unawaited(_newChat(null, startup: true));
      return;
    }
    final newest = chats.reduce((a, b) => a.id > b.id ? a : b);
    setState(() {
      _current = (machineId: machineId, id: newest.id, title: newest.title);
    });
  }

  void _selectMachine(String machineId, {_Current? chat}) {
    if (_machineId == machineId) return;
    _clearToast();
    _machineEpoch++;
    _restoreLastChat = false;
    _reload?.cancel();
    setState(() {
      _machineId = machineId;
      _groups = const [];
      _bots = const [];
      _latest = const [];
      _attention = null;
      _running.clear();
      _current = chat;
    });
    _load();
  }

  void _clearToast() {
    _toastTimer?.cancel();
    if (_actionFeedback != null) setState(() => _actionFeedback = null);
  }

  void _toast(String message) {
    _toastTimer?.cancel();
    setState(() => _actionFeedback = message);
    _toastTimer = Timer(const Duration(seconds: 4), _clearToast);
  }

  void _open(api.ChatSummary chat) {
    final machineId = _machineId;
    if (machineId == null) return;
    _clearToast();
    _restoreLastChat = false;
    setState(() {
      _current = (machineId: machineId, id: chat.id, title: chat.title);
      if (chat.botIds.length == 1) _chatBots[(machineId, chat.id)] = chat.botIds.single;
      _drawerOpen = false;
    });
  }

  Future<void> _newChat(int? projectId, {bool startup = false}) async {
    final machineId = _machineId;
    if (machineId == null) return;
    final epoch = _machineEpoch;
    if (!startup) _clearToast();
    final int id;
    try {
      id = await widget.bridge.createChat(machineId, projectId);
    } catch (_) {
      if (!startup && mounted && epoch == _machineEpoch) {
        _toast("Couldn't create the chat. Try again.");
      }
      return;
    }
    _startedFor.remove(machineId);
    if (!mounted || epoch != _machineEpoch) return;
    if (startup && _current != null) return;
    setState(() {
      _current = (machineId: machineId, id: id, title: 'New chat');
      _drawerOpen = false;
    });
    if (!_startupRouteOpen) _load();
  }

  Future<void> _pairAnother() async {
    final machine = await Navigator.of(context).push<api.MachineSummary>(
      MaterialPageRoute<api.MachineSummary>(
        builder: (_) => PairingScreen(
          bridge: widget.bridge,
          onPaired: (machine) => Navigator.of(context).pop(machine),
        ),
      ),
    );
    if (machine == null || !mounted) return;
    _start(select: machine.id);
  }

  /// The runtime picker: each runtime, then pairing another one.
  Future<void> _showRuntimes() async {
    final route = ModalBottomSheetRoute<({String? machineId, bool details})>(
      capturedThemes: InheritedTheme.capture(
        from: context,
        to: Navigator.of(context).context,
      ),
      isScrollControlled: false,
      builder: (sheet) {
        final colors = KantoColors.of(sheet);
        return SafeArea(
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                for (final machine in _machines)
                  ListTile(
                    leading: const Icon(Icons.computer_outlined),
                    title: Text(
                      machine.label,
                      style: TextStyle(
                        color: colors.textPrimary,
                        fontWeight: machine.id == _machineId
                            ? FontWeight.w600
                            : FontWeight.w400,
                      ),
                    ),
                    trailing: machine.id == _machineId
                        ? const Icon(Icons.check, size: 18)
                        : null,
                    selected: machine.id == _machineId,
                    onTap: () => Navigator.of(sheet).pop((machineId: machine.id, details: false)),
                  ),
                if (_machine case final machine?)
                  ListTile(
                    leading: const Icon(Icons.info_outline),
                    title: const Text('Machine details'),
                    onTap: () => Navigator.of(sheet).pop(
                      (machineId: machine.id, details: true),
                    ),
                  ),
                const Divider(),
                ListTile(
                  leading: const Icon(Icons.add),
                  title: Text(
                    'Add machine',
                    style: TextStyle(color: colors.textPrimary),
                  ),
                  onTap: () => Navigator.of(sheet).pop((machineId: null, details: false)),
                ),
              ],
            ),
          ),
        );
      },
    );
    final choice = await Navigator.of(context).push(route);
    await route.completed;
    if (choice == null || !mounted) return;
    final machineId = choice.machineId;
    if (machineId == null) {
      unawaited(_pairAnother());
    } else if (choice.details) {
      final machine = _machines.where((item) => item.id == machineId).firstOrNull;
      if (machine == null) return;
      await showModalBottomSheet<void>(
        context: context,
        isScrollControlled: true,
        builder: (_) => SettingsFormDialog(
          title: machine.label,
          controllers: const [],
          fields: [
            MachineDetailsView(bridge: widget.bridge, machineId: machine.id),
          ],
        ),
      );
    } else {
      _selectMachine(machineId);
    }
  }

  void _openDrawer() {
    _clearToast();
    setState(() => _drawerOpen = true);
    _load();
  }

  void _closeDrawer() {
    _clearToast();
    setState(() => _drawerOpen = false);
  }

  Future<void> _openDashboard({DashboardAsk? markAsk}) async {
    _closeDrawer();
    final chat = await showDashboard(
      context,
      bridge: widget.bridge,
      machines: _machines,
      markAsk: markAsk,
    );
    if (chat == null || !mounted) return;
    final current = (
      machineId: chat.machineId,
      id: chat.chatId,
      title: chat.title,
    );
    if (chat.machineId == _machineId) {
      setState(() => _current = current);
      _load();
    } else {
      _selectMachine(chat.machineId, chat: current);
    }
  }

  Future<void> _createProject() async {
    final machineId = _machineId;
    if (machineId == null) return;
    final epoch = _machineEpoch;
    _clearToast();
    final draft = _projectDraft;
    final title = await showDialog<String>(
      context: context,
      builder: (_) => NameDialog(
        title: 'Create project',
        action: 'Create',
        initial: draft != null && draft.$1 == machineId ? draft.$2 : '',
      ),
    );
    if (title == null || !mounted || epoch != _machineEpoch) return;
    try {
      await widget.bridge.createProject(machineId, title);
    } catch (_) {
      if (mounted && epoch == _machineEpoch) {
        _projectDraft = (machineId, title);
        _toast("Couldn't save the project.");
      }
      return;
    }
    if (!mounted || epoch != _machineEpoch) return;
    _projectDraft = null;
    _load();
  }

  Future<void> _botPage([api.BotInfo? bot]) async {
    final machineId = _machineId;
    if (machineId == null) return;
    await showBotPage(
      context,
      bridge: widget.bridge,
      machineId: machineId,
      bot: bot,
    );
    if (mounted && machineId == _machineId) _load();
  }

  Future<void> _newBotChat(api.BotInfo bot) async {
    final machineId = _machineId;
    if (machineId == null) return;
    final epoch = _machineEpoch;
    _clearToast();
    final int chatId;
    try {
      chatId = await widget.bridge.createChat(machineId, null);
      await widget.bridge.addChatBot(machineId, chatId, bot.id);
    } catch (_) {
      if (mounted && epoch == _machineEpoch) {
        _toast("Couldn't open the chat. Try again.");
      }
      return;
    }
    if (!mounted || epoch != _machineEpoch) return;
    _open(api.ChatSummary(id: chatId, title: 'New chat', botIds: [bot.id]));
    _load();
  }

  Future<void> _botChoice(api.BotInfo bot, BotChoice choice) async {
    final machineId = _machineId;
    if (machineId == null) return;
    if (choice == BotChoice.edit) {
      await _botPage(bot);
      return;
    }
    final epoch = _machineEpoch;
    _clearToast();
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Remove ${bot.name}?'),
        content: const Text('Its chats stay. It stops answering.'),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          TextButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Remove'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted || epoch != _machineEpoch) return;
    try {
      await widget.bridge.deleteBot(machineId, bot.id);
    } catch (_) {
      if (mounted && epoch == _machineEpoch) {
        _toast("Couldn't remove the bot. Try again.");
      }
      return;
    }
    if (mounted && epoch == _machineEpoch) _load();
  }

  Future<void> _chatChoice(api.ChatSummary chat, ChatChoice choice) async {
    final machineId = _machineId;
    if (machineId == null) return;
    int? projectId;
    for (final group in _groups) {
      if (group.chats.any((item) => item.id == chat.id)) {
        projectId = group.projectId;
      }
    }
    final title = await applyChatChoice(
      context,
      choice: choice,
      bridge: widget.bridge,
      machineId: machineId,
      chat: chat,
      projectId: projectId,
    );
    if (!mounted || machineId != _machineId || title == null) return;
    if (_current?.id == chat.id) {
      setState(
        () => _current = title.isEmpty
            ? null
            : (machineId: machineId, id: chat.id, title: title),
      );
    }
    _load();
  }

  void _openScheduled() {
    _closeDrawer();
    unawaited(
      Navigator.of(context).push<void>(
        MaterialPageRoute<void>(
          builder: (_) =>
              SchedulesPage(bridge: widget.bridge, machineId: _machineId),
        ),
      ),
    );
  }

  String? _projectTitle(int chatId) {
    for (final group in _groups) {
      if (group.projectId != null &&
          group.chats.any((chat) => chat.id == chatId)) {
        return group.title;
      }
    }
    return null;
  }

  void _openSettings() {
    _closeDrawer();
    unawaited(
      Navigator.of(context).push<void>(
        MaterialPageRoute<void>(
          builder: (_) =>
              SettingsScreen(bridge: widget.bridge, machineId: _machineId),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final message = _actionFeedback;
    return Stack(
      fit: StackFit.expand,
      children: [
        _buildDrawer(),
        if (message != null)
          Positioned(
            bottom:
                MediaQuery.paddingOf(context).bottom +
                (_drawerOpen ? drawerRow + 14.4 : 0) +
                18,
            left: 16,
            right: 16,
            child: PhoneActionToast(message: message),
          ),
      ],
    );
  }

  Widget _buildDrawer() {
    final machine = _machine;
    final current = _current;
    return PopScope(
      canPop: !_drawerOpen,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop && _drawerOpen) _closeDrawer();
      },
      child: DrawerShell(
        open: _drawerOpen,
        onClose: _closeDrawer,
        onSettled: (open) {
          _clearToast();
          setState(() => _drawerOpen = open);
          if (open) _load();
        },
        drawer: Sidebar(
          key: ValueKey(_machineId),
          groups: _groups,
          bots: _bots,
          latest: _latest,
          attention: _attention,
          running: _running.keys.toSet(),
          currentChatId: current?.id,
          currentBotId: current == null
              ? null
              : _chatBots[(current.machineId, current.id)],
          machineLabel: machine?.label,
          onScheduled: _openScheduled,
          onNewBotChat: (bot) => unawaited(_newBotChat(bot)),
          onNewBot: () => unawaited(_botPage()),
          onBotChoice: (bot, choice) => unawaited(_botChoice(bot, choice)),
          onChatChoice: (chat, choice) => unawaited(_chatChoice(chat, choice)),
          onCreateProject: () => unawaited(_createProject()),
          onOpenChat: _open,
          onNewChat: machine == null ? null : () => unawaited(_newChat(null)),
          onNewProjectChat: (projectId) => unawaited(_newChat(projectId)),
          onMachine: () => unawaited(_showRuntimes()),
          onSettings: _openSettings,
          onDashboard: () => unawaited(_openDashboard()),
        ),
        card: (progress) => _card(progress, current),
      ),
    );
  }

  Widget _card(double progress, _Current? current) {
    if (current == null) {
      // The drawer still opens while no chat is selected.
      return Scaffold(
        backgroundColor: KantoColors.of(context).chatCanvas,
        body: Column(
          children: [
            SafeArea(
              bottom: false,
              child: PhoneTopBar(
                title: 'Kanto',
                onMenu: _openDrawer,
                onNewChat: null,
                onWorkspace: null,
              ),
            ),
          ],
        ),
      );
    }
    return ChatScreen(
      key: ValueKey('chat-${current.machineId}-${current.id}'),
      bridge: widget.bridge,
      machineId: current.machineId,
      chatId: current.id,
      title: current.title,
      openingChat: _groups
          .expand((group) => group.chats)
          .where((chat) => chat.id == current.id)
          .firstOrNull,
      projectTitle: _projectTitle(current.id),
      botId: _chatBots[(current.machineId, current.id)],
      onBotAsk: (id) => unawaited(
        _openDashboard(markAsk: (machineId: current.machineId, askId: id)),
      ),
      onFork: (chat) {
        _open(chat);
        _load();
      },
      pendingSends: widget.pendingSends,
      composerChoices: _composerChoices.putIfAbsent((
        current.machineId,
        current.id,
      ), ComposerChoices.new),
      onMenu: _openDrawer,
      onNewChat: () => unawaited(_newChat(null)),
      contentOpacity: 1 - 0.5 * progress,
    );
  }
}
