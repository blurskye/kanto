import 'dart:async';

import 'package:flutter/material.dart';

import '../bot_avatar.dart';
import '../color_tokens.dart';
import '../phone_motion.dart';
import '../phone_focus.dart';
import '../rust/api.dart' as api;
import 'chat_options.dart';
import 'relative_time.dart';
import 'sidebar_icons.dart';
import 'sidebar_parts.dart';

/// The phone's navigation drawer, after the design mock's phone sidebar: Search
/// on top; New chat and Scheduled; the Bots | Projects | Chats switcher; one
/// footer row with the machine, Dashboard and Settings. Search, Find a project
/// and a project's page open over the lists, which stay mounted underneath.
/// Hold a row for its sheet.
class Sidebar extends StatefulWidget {
  const Sidebar({
    super.key,
    required this.groups,
    required this.bots,
    required this.latest,
    required this.attention,
    required this.running,
    required this.machineLabel,
    required this.onOpenChat,
    required this.onNewChat,
    required this.onNewProjectChat,
    required this.onScheduled,
    required this.onDashboard,
    required this.onSettings,
    required this.onMachine,
    required this.onNewBotChat,
    required this.onNewBot,
    required this.onBotChoice,
    required this.onChatChoice,
    required this.onCreateProject,
    this.currentChatId,
    this.currentBotId,
  });

  final List<api.ProjectGroup> groups;
  final List<api.BotInfo> bots;

  /// The last words in each bot's own chat and each group chat.
  final List<api.LatestWords> latest;

  /// What needs the person; null until it loads.
  final api.AttentionFeed? attention;

  /// Chats with a run going.
  final Set<int> running;
  final String? machineLabel;

  final int? currentChatId;
  final String? currentBotId;
  final ValueChanged<api.ChatSummary> onOpenChat;
  final VoidCallback? onNewChat;
  final ValueChanged<int> onNewProjectChat;
  final VoidCallback onScheduled;
  final VoidCallback onDashboard;
  final VoidCallback onSettings;
  final VoidCallback onMachine;
  final ValueChanged<api.BotInfo> onNewBotChat;
  final VoidCallback onNewBot;
  final void Function(api.BotInfo bot, BotChoice choice) onBotChoice;
  final void Function(api.ChatSummary chat, ChatChoice choice) onChatChoice;
  final VoidCallback onCreateProject;

  @override
  State<Sidebar> createState() => _SidebarState();
}

enum _View { bots, projects, chats }

enum _PageKind { search, projects, project, bot }

/// A page over the lists. [query] and [limit] are kept while a page on top of
/// it is open, so Back returns to them.
class _Page {
  _Page(this.kind, [this.projectId, this.botId]);
  final _PageKind kind;
  final int? projectId;
  final String? botId;
  String query = '';
  int limit = _pageSize;
}

const _pageSize = 10;
const _labels = ['Bots', 'Projects', 'Chats'];

class _SidebarState extends State<Sidebar> {
  _View _view = _View.projects;
  final List<_Page> _pages = [];
  final _query = TextEditingController();
  final _field = FocusNode();
  final _clock = Stopwatch()..start();
  final _shown = <(int, bool), api.PhoneRowStatus>{};
  final _pending = <(int, bool), (api.PhoneRowStatus, int)>{};
  Timer? _settle;

  @override
  void initState() {
    super.initState();
    _syncStatuses();
    _query.addListener(() {
      final page = _page;
      if (page == null || page.query == _query.text) return;
      setState(() {
        page.query = _query.text;
        page.limit = _pageSize;
      });
    });
  }

  @override
  void didUpdateWidget(Sidebar oldWidget) {
    super.didUpdateWidget(oldWidget);
    final id = _page?.botId;
    if (id != null && !widget.bots.any((bot) => bot.id == id)) _back();
    if (widget.machineLabel != oldWidget.machineLabel) {
      _shown.clear();
      _pending.clear();
    }
    _syncStatuses();
  }

  void _syncStatuses({int? deadline}) {
    _settle?.cancel();
    final now = deadline ?? _clock.elapsedMilliseconds;
    int? next;
    final keys = <(int, bool)>{};
    for (final group in widget.groups) {
      for (final chat in group.chats) {
        for (final bot in [false, true]) {
          final key = (chat.id, bot);
          keys.add(key);
          var raw = (bot ? chat.botStatus : chat.status) ?? api.PhoneRowStatus.idle;
          if (widget.running.contains(chat.id) &&
              _rank(raw) == 2 && raw != api.PhoneRowStatus.limited) {
            raw = api.PhoneRowStatus.working;
          }
          if (_shown[key] == api.PhoneRowStatus.working &&
              (raw == api.PhoneRowStatus.idle ||
               raw == api.PhoneRowStatus.done ||
               raw == api.PhoneRowStatus.failed)) {
            final pending = _pending[key];
            final due = pending != null && pending.$1 == raw ? pending.$2 : now + 5000;
            if (due > now) {
              _pending[key] = (raw, due);
              if (next == null || due < next) next = due;
              continue;
            }
          }
          _pending.remove(key);
          _shown[key] = raw;
        }
      }
    }
    _shown.removeWhere((key, _) => !keys.contains(key));
    _pending.removeWhere((key, _) => !keys.contains(key));
    if (next case final int due) {
      _settle = Timer(Duration(milliseconds: due - now), () {
        if (mounted) setState(() => _syncStatuses(deadline: due));
      });
    }
  }

  api.PhoneRowStatus _status(int? chatId, {bool bot = false}) =>
      _shown[(chatId, bot)] ??
      (widget.running.contains(chatId) ? api.PhoneRowStatus.working : api.PhoneRowStatus.idle);

  int _rank(api.PhoneRowStatus status) => switch (status) {
    api.PhoneRowStatus.ask => 0,
    api.PhoneRowStatus.question => 1,
    _ => 2,
  };

  @override
  void dispose() {
    _settle?.cancel();
    _query.dispose();
    _field.dispose();
    super.dispose();
  }

  _Page? get _page => _pages.isEmpty ? null : _pages.last;

  List<api.ProjectGroup> get _projects => [
    for (final group in widget.groups)
      if (group.projectId != null) group,
  ];

  /// Every chat, newest first.
  List<api.ChatSummary> get _chats {
    final chats = [for (final group in widget.groups) ...group.chats];
    chats.sort(_newestFirst);
    return chats;
  }

  static int _newestFirst(api.ChatSummary a, api.ChatSummary b) {
    final at = (b.updatedAt ?? 0).compareTo(a.updatedAt ?? 0);
    return at != 0 ? at : b.id.compareTo(a.id);
  }

  int? _projectOf(int chatId) {
    for (final group in widget.groups) {
      if (group.chats.any((chat) => chat.id == chatId)) return group.projectId;
    }
    return null;
  }

  void _open(_PageKind kind, [int? projectId, String? botId]) {
    final page = _page;
    if (page != null) page.query = _query.text;
    setState(() => _pages.add(_Page(kind, projectId, botId)));
    _query.text = '';
    if (kind == _PageKind.search) {
      _field.requestFocus();
    } else {
      _field.unfocus();
    }
  }

  void _back() {
    if (_pages.isEmpty) return;
    setState(() => _pages.removeLast());
    _query.text = _page?.query ?? '';
    _field.unfocus();
  }

  /// Leaves every page: a chat was chosen.
  void _done() {
    if (_pages.isEmpty) return;
    setState(_pages.clear);
    _query.text = '';
    _field.unfocus();
  }

  void _openChat(api.ChatSummary chat) {
    _done();
    widget.onOpenChat(chat);
  }

  Future<void> _holdChat(api.ChatSummary chat) async {
    final choice = await showChatSheet(
      context,
      chat: chat,
      projects: _projects,
      projectId: _projectOf(chat.id),
    );
    if (choice != null) widget.onChatChoice(chat, choice);
  }

  Future<void> _holdBot(api.BotInfo bot) async {
    final choice = await showBotSheet(context, bot);
    if (choice != null) widget.onBotChoice(bot, choice);
  }

  @override
  Widget build(BuildContext context) {
    final page = _page;
    final searching = page != null;
    return PopScope(
      canPop: !searching,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _back();
      },
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (page != null && page.kind != _PageKind.search) _heading(page),
          PhoneFocusRegion(child: _searchHeader(page)),
          if (!searching) PhoneFocusRegion(child: _nav()),
          Expanded(
            child: PhoneFocusRegion(
              child: Stack(
                children: [
                  Positioned.fill(
                    child: Offstage(
                      offstage: searching,
                      child: TickerMode(
                        enabled: !searching,
                        child: ExcludeFocus(
                          excluding: searching,
                          child: _lists(),
                        ),
                      ),
                    ),
                  ),
                  if (page != null) Positioned.fill(child: _pageBody(page)),
                ],
              ),
            ),
          ),
          if (!searching)
            PhoneFocusRegion(
              child: DrawerFooter(
                machine: widget.machineLabel ?? 'No machine',
                needs: widget.attention?.count ?? 0,
                onMachine: widget.onMachine,
                onDashboard: widget.onDashboard,
                onSettings: widget.onSettings,
              ),
            ),
        ],
      ),
    );
  }

  Widget _heading(_Page page) {
    final colors = KantoColors.of(context);
    final title = switch (page.kind) {
      _PageKind.project => _projectTitle(page.projectId),
      _PageKind.bot => _botFor(page)?.name ?? '',
      _ => 'Projects',
    };
    return SizedBox(
      height: 56,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12),
        child: Row(
          children: [
            _IconButton(
              glyph: SidebarGlyph.back,
              label: 'Back to navigation',
              onTap: _back,
            ),
            const SizedBox(width: 7.2),
            Expanded(
              child: Text(
                title,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: drawerStyle(
                  colors.textPrimary,
                  size: 20,
                  weight: FontWeight.w600,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  api.BotInfo? _botFor(_Page page) =>
      widget.bots.where((bot) => bot.id == page.botId).firstOrNull;

  String _projectTitle(int? projectId) {
    for (final group in _projects) {
      if (group.projectId == projectId) return group.title;
    }
    return 'Project';
  }

  Widget _searchHeader(_Page? page) {
    final colors = KantoColors.of(context);
    final searching = page != null;
    final list = searching && page.kind != _PageKind.search;
    final hint = switch (page?.kind) {
      _PageKind.project => 'Search project chats...',
      _PageKind.bot => 'Search bot chats...',
      _PageKind.projects => 'Search projects...',
      _ => 'Search all chats...',
    };
    return Padding(
      padding: const EdgeInsets.symmetric(
        vertical: 7.2,
        horizontal: drawerGutter,
      ),
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 200),
        height: 48,
        padding: const EdgeInsets.all(1.8),
        decoration: BoxDecoration(
          color: searching ? colors.raised : colors.panel,
          borderRadius: BorderRadius.circular(24),
        ),
        child: Row(
          children: [
            if (!list)
              _IconButton(
                glyph: searching ? SidebarGlyph.back : SidebarGlyph.search,
                label: searching ? 'Close search' : 'Open search',
                onTap: searching ? _back : () => _open(_PageKind.search),
              ),
            Expanded(
              child: searching
                  ? Padding(
                      padding: EdgeInsets.symmetric(
                        horizontal: list ? 14.4 : 7.2,
                      ),
                      child: TextField(
                        controller: _query,
                        focusNode: _field,
                        autocorrect: false,
                        enableSuggestions: false,
                        textInputAction: TextInputAction.search,
                        cursorColor: colors.textPrimary,
                        style: drawerStyle(colors.textPrimary),
                        decoration: InputDecoration.collapsed(
                          hintText: hint,
                          hintStyle: drawerStyle(colors.textMuted),
                        ),
                      ),
                    )
                  : DrawerTap(
                      onTap: () => _open(_PageKind.search),
                      radius: 24,
                      pressed: Colors.transparent,
                      label: 'Search',
                      child: SizedBox.expand(
                        child: Align(
                          alignment: Alignment.centerLeft,
                          child: Padding(
                            padding: const EdgeInsets.only(left: 3.6),
                            child: Text(
                              'Search',
                              style: drawerStyle(colors.textSecondary),
                            ),
                          ),
                        ),
                      ),
                    ),
            ),
            if (searching && _query.text.isNotEmpty)
              _IconButton(
                glyph: SidebarGlyph.x,
                label: 'Clear search',
                onTap: () {
                  _query.clear();
                  _field.requestFocus();
                },
              ),
          ],
        ),
      ),
    );
  }

  Widget _nav() => Padding(
    padding: const EdgeInsets.fromLTRB(drawerGutter, 1.8, drawerGutter, 9),
    child: Column(
      children: [
        DrawerNavRow(
          glyph: SidebarGlyph.edit,
          label: 'New chat',
          strong: true,
          onTap: widget.onNewChat,
        ),
        const SizedBox(height: .9),
        DrawerNavRow(
          glyph: SidebarGlyph.calendar,
          label: 'Scheduled',
          onTap: widget.onScheduled,
        ),
      ],
    ),
  );

  Widget _lists() => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      DrawerSegments(
        labels: _labels,
        index: _view.index,
        onSelect: (index) => setState(() => _view = _View.values[index]),
      ),
      Expanded(
        child: DrawerTrack(
          index: _view.index,
          children: [_botsPane(), _projectsPane(), _chatsPane()],
        ),
      ),
    ],
  );

  Widget _pane(String key, List<Widget> children) => ListView(
    key: PageStorageKey(key),
    padding: const EdgeInsets.fromLTRB(drawerGutter, 0, drawerGutter, 10.8),
    children: children,
  );

  Widget _empty(String text) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 9, horizontal: drawerPad),
    child: Text(text, style: drawerStyle(KantoColors.of(context).textMuted)),
  );

  Widget _chatRow(
    api.ChatSummary chat, {
    bool nested = false,
    bool botPage = false,
  }) => DrawerChatRow(
    key: ValueKey('chat-${chat.id}'),
    title: chat.title,
    needsOk: botPage && (widget.attention?.rows.any((row) =>
        row.chatId == chat.id && !row.seen && row.kind is api.AttentionKind_BotAsk) ?? false),
    nested: nested,
    selected: chat.id == widget.currentChatId,
    status: _status(chat.id),
    onTap: () => _openChat(chat),
    onLongPress: () => unawaited(_holdChat(chat)),
  );

  /// A row's second line: working, else the last thing said, else nothing yet.
  static String _detail(String? preview, bool working) {
    if (working) return 'Working…';
    return (preview == null || preview.isEmpty) ? 'No chats yet' : preview;
  }

  Widget _botsPane() {
    final now = nowSeconds();
    final chats = {for (final chat in _chats) chat.id: chat};
    final seeds = {for (final bot in widget.bots) bot.id: faceSeed(bot)};
    final words = {for (final row in widget.latest) row.chatId: row.preview};
    final threads = {
      for (final row in widget.latest)
        if (row.botId != null) row.botId!: row.chatId,
    };
    final groups = [
      for (final chat in _chats)
        if (chat.botIds.length > 1) chat,
    ];
    return _pane('bots', [
      for (final rank in [0, 1, 2]) ...[
      for (final bot in widget.bots)
        if (_rank(_status(threads[bot.id], bot: true)) == rank)
        Builder(
          key: ValueKey('bot-${bot.id}'),
          builder: (context) {
            final threadId = threads[bot.id];
            final status = _status(threadId, bot: true);
            final working = status == api.PhoneRowStatus.working;
            return DrawerBotRow(
              face: BotAvatar(
                seed: faceSeed(bot),
                picture: bot.icon,
                size: 40,
                working: working,
              ),
              status: status,
              name: bot.name,
              time: relativeTime(chats[threadId]?.updatedAt, now),
              detail: _detail(words[threadId], working),
              selected:
                  widget.currentBotId == bot.id ||
                  (threadId != null && threadId == widget.currentChatId),
              onTap: () => _open(_PageKind.bot, null, bot.id),
              onLongPress: () => unawaited(_holdBot(bot)),
            );
          },
        ),
      for (final chat in groups)
        if (_rank(_status(chat.id, bot: true)) == rank)
        DrawerBotRow(
          key: ValueKey('group-${chat.id}'),
          face: BotCluster(
            seeds: [for (final id in chat.botIds) seeds[id] ?? id],
            size: 40,
          ),
          name: chat.title,
          time: relativeTime(chat.updatedAt, now),
          status: _status(chat.id, bot: true),
          detail: _detail(words[chat.id], _status(chat.id, bot: true) == api.PhoneRowStatus.working),
          selected: chat.id == widget.currentChatId,
          onTap: () => _openChat(chat),
          onLongPress: () => unawaited(_holdChat(chat)),
        ),
      ],
      if (widget.bots.isEmpty) _empty('No bots yet.'),
      Padding(
        padding: const EdgeInsets.only(top: 3.6),
        child: DrawerNavRow(
          glyph: SidebarGlyph.plus,
          label: 'New bot',
          semanticLabel: 'Create bot',
          quiet: true,
          onTap: widget.onNewBot,
        ),
      ),
    ]);
  }

  Widget _projectsPane() {
    final colors = KantoColors.of(context);
    return _pane('projects', [
      // The overview shows four projects, each with its two newest chats;
      // Find a project opens every one.
      for (final project in _projects.take(4))
        Padding(
          key: ValueKey('project-${project.projectId}'),
          padding: const EdgeInsets.only(bottom: 5.4),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              DrawerTap(
                onTap: () => _open(_PageKind.project, project.projectId),
                label: project.title,
                child: SizedBox(
                  height: drawerRow,
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: drawerPad),
                    child: Row(
                      children: [
                        SidebarIcon(
                          SidebarGlyph.folder,
                          color: colors.textMuted,
                        ),
                        const SizedBox(width: drawerPad),
                        Expanded(
                          child: Text(
                            project.title,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: drawerStyle(
                              colors.textPrimary,
                              weight: FontWeight.w500,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
              const SizedBox(height: .9),
              for (final chat in ([
                ...project.chats,
              ]..sort(_newestFirst)).take(2))
                _chatRow(chat, nested: true),
              const SizedBox(height: 2.7),
            ],
          ),
        ),
      DrawerNavRow(
        glyph: SidebarGlyph.plus,
        label: 'New project',
        semanticLabel: 'Create project',
        quiet: true,
        onTap: widget.onCreateProject,
      ),
      DrawerNavRow(
        glyph: SidebarGlyph.search,
        label: 'Find a project',
        semanticLabel: 'Search projects',
        quiet: true,
        onTap: () => _open(_PageKind.projects),
      ),
    ]);
  }

  Widget _chatsPane() {
    final chats = _chats;
    return _pane('chats', [
      for (final chat in chats) _chatRow(chat),
      if (chats.isEmpty) _empty('No chats yet.'),
    ]);
  }

  Widget _pageBody(_Page page) {
    final colors = KantoColors.of(context);
    final needle = page.query.trim().toLowerCase();
    final ready = page.kind != _PageKind.search || needle.runes.length >= 2;
    final chats = switch (page.kind) {
      _PageKind.projects => <api.ChatSummary>[],
      _PageKind.project => [
        for (final group in _projects)
          if (group.projectId == page.projectId) ...group.chats,
      ]..sort(_newestFirst),
      _PageKind.search => _chats,
      _PageKind.bot => [
        for (final chat in _chats)
          if (chat.botIds.length == 1 && chat.botIds.single == page.botId) chat,
      ],
    }.where((chat) => chat.title.toLowerCase().contains(needle)).toList();
    final projects = page.kind == _PageKind.project || page.kind == _PageKind.bot
        ? <api.ProjectGroup>[]
        : _projects
              .where((group) => group.title.toLowerCase().contains(needle))
              .toList();
    final total = chats.length + projects.length;
    final shownChats = chats.take(page.limit).toList();
    final shownProjects = projects
        .take(page.limit - shownChats.length)
        .toList();
    final heading = page.kind == _PageKind.project
        ? _projectTitle(page.projectId)
        : 'Chats';

    Widget status(String text) => ConstrainedBox(
      constraints: const BoxConstraints(minHeight: 86.4),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 36, horizontal: 18),
        child: Center(
          child: Text(
            text,
            textAlign: TextAlign.center,
            style: drawerStyle(colors.textMuted, size: 13.5),
          ),
        ),
      ),
    );
    Widget section(String text) => Padding(
      padding: const EdgeInsets.fromLTRB(3.6, 12.6, 3.6, 7.2),
      child: Text(
        text,
        style: drawerStyle(
          colors.textMuted,
          size: 10.8,
          weight: FontWeight.w600,
        ).copyWith(letterSpacing: .02 * 10.8),
      ),
    );

    final bot = _botFor(page);
    final rows = <Widget>[
      if (bot != null)
        Row(
          mainAxisAlignment: MainAxisAlignment.end,
          children: [
            TextButton(
              onPressed: () => widget.onNewBotChat(bot),
              child: Text('New chat', semanticsLabel: 'New chat with ${bot.name}'),
            ),
            TextButton(
              onPressed: () => widget.onBotChoice(bot, BotChoice.edit),
              child: Text('Edit bot', semanticsLabel: 'Edit ${bot.name}'),
            ),
          ],
        ),
      if (page.kind == _PageKind.projects)
        Align(
          alignment: Alignment.centerRight,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 7.2),
            child: DrawerTap(
              onTap: widget.onCreateProject,
              radius: 5.4,
              label: 'New project',
              child: ConstrainedBox(
                constraints: const BoxConstraints(minHeight: drawerRow),
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 8.1),
                  child: Center(
                    widthFactor: 1,
                    child: Text(
                      'New project',
                      style: drawerStyle(colors.textSecondary, size: 10.8),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      if (needle.isNotEmpty && ready)
        section(total == 1 ? '1 match' : '$total matches'),
      if (!ready)
        status('Type at least 2 characters')
      else if (total == 0) ...[
        if (needle.isEmpty && page.kind == _PageKind.project) ...[
          status('No chats yet'),
          _newChatIn(page.projectId!, heading),
        ] else if (needle.isEmpty && bot != null) ...[
          status('No chats yet'),
          _newChatAction('New chat with ${bot.name}', () => widget.onNewBotChat(bot)),
        ] else
          status('No results found'),
      ] else ...[
        if (shownChats.isNotEmpty) ...[
          if (page.kind == _PageKind.search) section('Chats'),
          for (final chat in shownChats)
            _chatRow(chat, botPage: bot != null),
        ],
        if (shownProjects.isNotEmpty) ...[
          if (page.kind == _PageKind.search) section('Projects'),
          for (final project in shownProjects) _projectResult(project),
        ],
        if (total > page.limit)
          DrawerTap(
            onTap: () => setState(() => page.limit += _pageSize),
            radius: 10.8,
            label: 'Load more',
            child: SizedBox(
              height: drawerRow,
              child: Center(
                child: Text(
                  'Load more',
                  style: drawerStyle(
                    colors.textMuted,
                    size: 10.8,
                    weight: FontWeight.w600,
                  ),
                ),
              ),
            ),
          ),
      ],
    ];
    return ColoredBox(
      color: colors.navigationCanvas,
      child: ListView(
        key: ValueKey('page-${page.kind.name}-${page.projectId ?? page.botId}'),
        padding: const EdgeInsets.fromLTRB(drawerGutter, 0, drawerGutter, 10.8),
        children: rows,
      ),
    );
  }

  Widget _newChatIn(int projectId, String name) =>
      _newChatAction('New chat in $name', () {
        _done();
        widget.onNewProjectChat(projectId);
      });

  Widget _newChatAction(String label, VoidCallback onTap) {
    final colors = KantoColors.of(context);
    return DrawerTap(
      onTap: onTap,
      label: label,
      child: Ink(
        decoration: BoxDecoration(
          color: colors.panel,
          border: Border.all(color: colors.border),
          borderRadius: BorderRadius.circular(7.2),
        ),
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 48),
          child: Padding(
            padding: const EdgeInsets.symmetric(
              vertical: 7.2,
              horizontal: 10.8,
            ),
            child: Center(
              child: Text(
                label,
                textAlign: TextAlign.center,
                style: drawerStyle(colors.textPrimary, size: 11.7),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _projectResult(api.ProjectGroup project) {
    final colors = KantoColors.of(context);
    return DrawerTap(
      key: ValueKey('result-${project.projectId}'),
      onTap: () => _open(_PageKind.project, project.projectId),
      radius: 12.6,
      label: project.title,
      child: ConstrainedBox(
        constraints: const BoxConstraints(minHeight: drawerRow),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 10.8),
          child: Row(
            children: [
              SidebarIcon(
                SidebarGlyph.folder,
                size: 16.2,
                color: colors.textMuted,
              ),
              const SizedBox(width: 9),
              Expanded(
                child: Text(
                  project.title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: drawerStyle(
                    colors.textSecondary,
                    size: 12.6,
                    weight: FontWeight.w600,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// A round 44px icon button in the search bar and page heading.
class _IconButton extends StatelessWidget {
  const _IconButton({
    required this.glyph,
    required this.label,
    required this.onTap,
  });

  final SidebarGlyph glyph;
  final String label;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return SizedBox.square(
      dimension: drawerRow,
      child: DrawerTap(
        onTap: onTap,
        radius: 22,
        pressed: colors.selected,
        label: label,
        child: Center(
          // The magnifier turns away while the back arrow turns in.
          child: AnimatedSwitcher(
            duration: phoneReducedMotion(context)
                ? Duration.zero
                : const Duration(milliseconds: 250),
            transitionBuilder: (child, animation) => RotationTransition(
              turns: Tween(begin: -.25, end: 0.0).animate(animation),
              child: ScaleTransition(
                scale: Tween(begin: .7, end: 1.0).animate(animation),
                child: FadeTransition(opacity: animation, child: child),
              ),
            ),
            child: SidebarIcon(
              glyph,
              key: ValueKey(glyph),
              color: colors.textSecondary,
            ),
          ),
        ),
      ),
    );
  }
}
