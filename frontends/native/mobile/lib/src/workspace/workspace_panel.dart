import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:url_launcher/url_launcher.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../grabber_sheet.dart';
import '../icons.dart';
import '../phone_motion.dart';
import '../phone_focus.dart';
import '../rust/api.dart' as api;
import 'browser.dart';
import 'editor.dart';
import 'subagents.dart';
import 'terminal.dart';
import 'tool_style.dart';

Future<void> showWorkspace(
  BuildContext context, {
  required KantoBridge bridge,
  required String machineId,
  required int chatId,
}) => Navigator.of(context).push<void>(
  phonePanelRoute(
    context,
    builder: (_) =>
        WorkspacePanel(bridge: bridge, machineId: machineId, chatId: chatId),
  ),
);

/// The phone tools frame, after the design mock's PhoneTools and the web's
/// `features/workspace/phone.rs`: where you are on top (a website's address
/// pill, the Editor's files, or a plain title), one bottom bar, and bottom
/// sheets for the open tools and the rare actions.
///
/// Each opened tool stays mounted when switching tools, retaining editor
/// buffers and terminal input. Leaving Tools never stops an agent run.
class WorkspacePanel extends StatefulWidget {
  const WorkspacePanel({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.chatId,
  });

  final KantoBridge bridge;
  final String machineId;
  final int chatId;

  @override
  State<WorkspacePanel> createState() => _WorkspacePanelState();
}

/// What the New tab page and the sheet's new row open, in design order.
enum PhoneTool {
  browser('Browser', ToolGlyph.globe),
  terminal('Terminal', ToolGlyph.terminal),
  editor('Editor', ToolGlyph.code),
  subagents('Subagents', ToolGlyph.users);

  const PhoneTool(this.label, this.glyph);
  final String label;
  final ToolGlyph glyph;
}

/// Why Terminal and Editor are greyed out.
const _needsProject = 'Open a project to use the terminal and editor.';

class _ToolTab {
  _ToolTab(this.tool, this.number);
  final PhoneTool tool;
  final int number;
  final terminal = GlobalKey<PhoneTerminalState>();
  bool dirty = false;

  /// The Editor's file on screen.
  String? file;
  String get label => number == 1 ? tool.label : '${tool.label} $number';
}

/// One open tool as the Tools sheet lists it: a tab, or one page of the
/// browser.
class _Row {
  const _Row(this.tab, this.name, this.detail, {this.page, this.current});
  final _ToolTab tab;
  final String name;

  /// One quiet line under the name: where a page or file is.
  final String detail;
  final api.PhoneBrowserTab? page;
  final bool? current;
}

class _WorkspacePanelState extends State<WorkspacePanel> {
  final List<_ToolTab> _open = [];
  final _browser = GlobalKey<PhoneBrowserState>();

  /// Bumped on every change, so open sheets redraw with the panel.
  final _revision = ValueNotifier(0);
  bool? _projectAvailable;
  Timer? _projectRetry;
  int _projectRead = 0;
  _ToolTab? _active;
  bool _allowExit = false;

  @override
  void initState() {
    super.initState();
    _loadProject();
  }

  @override
  void didUpdateWidget(WorkspacePanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId ||
        oldWidget.chatId != widget.chatId) {
      _projectRetry?.cancel();
      _projectAvailable = null;
      _loadProject();
    }
  }

  @override
  void dispose() {
    _projectRetry?.cancel();
    _revision.dispose();
    super.dispose();
  }

  void _update(VoidCallback change) {
    setState(change);
    _revision.value++;
  }

  Future<void> _loadProject([int delaySeconds = 1]) async {
    final read = ++_projectRead;
    final chat = widget.chatId;
    try {
      final groups = await widget.bridge.listChats(widget.machineId);
      if (!mounted || read != _projectRead) return;
      _update(() {
        _projectAvailable = groups.any(
          (group) =>
              group.projectId != null &&
              group.chats.any((item) => item.id == chat),
        );
      });
    } catch (_) {
      if (!mounted || read != _projectRead) return;
      _projectRetry = Timer(
        Duration(seconds: delaySeconds),
        () => _loadProject(delaySeconds < 16 ? delaySeconds * 2 : 16),
      );
    }
  }

  bool _available(PhoneTool tool) =>
      tool == PhoneTool.browser ||
      tool == PhoneTool.subagents ||
      _projectAvailable == true;

  Future<void> _beforeCheckout() async {
    if (_editorDirty) {
      throw StateError(
        'Save or close changed files before switching branch or worktree.',
      );
    }
    for (final tab in _open.where((tab) => tab.tool == PhoneTool.terminal)) {
      await tab.terminal.currentState?.closeSession();
    }
    if (mounted) {
      _update(() {
        _open.removeWhere((tab) => tab.tool == PhoneTool.terminal);
        if (!_open.contains(_active)) _active = _open.lastOrNull;
      });
    }
  }

  bool get _editorDirty => _open.any((tab) => tab.dirty);

  Future<void> _leave() async {
    if (_editorDirty) {
      final discard = await showPhoneDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: const Text('Discard changes?'),
          content: const Text('The editor has unsaved changes.'),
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
      );
      if (discard != true || !mounted) return;
    }
    if (!mounted) return;
    setState(() => _allowExit = true);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) Navigator.pop(context);
    });
  }

  void _select(PhoneTool tool, {bool create = false}) {
    final existing = _open.where((tab) => tab.tool == tool).lastOrNull;
    if (existing != null &&
        (!create || tool == PhoneTool.browser || tool == PhoneTool.subagents)) {
      _update(() => _active = existing);
      if (create && tool == PhoneTool.browser) _browser.currentState?.newTab();
      return;
    }
    var number = 1;
    while (_open.any((tab) => tab.tool == tool && tab.number == number)) {
      number++;
    }
    final tab = _ToolTab(tool, number);
    _update(() {
      _open.add(tab);
      _active = tab;
    });
  }

  Future<void> _close(_ToolTab tab) async {
    // Editors own their unsaved text; closing is explicit, never a switch side effect.
    if (tab.dirty) {
      final discard = await showPhoneDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: const Text('Close Editor?'),
          content: const Text('Unsaved changes will be lost.'),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context, false),
              child: const Text('Cancel'),
            ),
            TextButton(
              onPressed: () => Navigator.pop(context, true),
              child: const Text('Close'),
            ),
          ],
        ),
      );
      if (discard != true || !mounted) return;
    }
    _update(() {
      _open.remove(tab);
      if (_active == tab) _active = _open.lastOrNull;
    });
  }

  /// Closes one row: a browser page, or the browser with its last page.
  Future<void> _remove(_Row row) async {
    final page = row.page;
    final pages = _browser.currentState?.tabs ?? const [];
    if (page != null && pages.length > 1) {
      await _browser.currentState?.closeTab(page.id);
    } else {
      await _close(row.tab);
    }
  }

  /// The open tools: each tab, and each page of the browser.
  List<_Row> _rows() => [
    for (final tab in _open)
      if (tab.tool == PhoneTool.browser &&
          (_browser.currentState?.tabs.isNotEmpty ?? false))
        for (final page in _browser.currentState!.tabs)
          _Row(
            tab,
            _pageName(page),
            _blank(page.url) ? '' : shownUrl(page.url),
            page: page,
            current: _active == tab && page.active,
          )
      else if (tab.tool == PhoneTool.browser)
        _browserRow(tab)
      else
        _Row(
          tab,
          tab.label,
          tab.tool == PhoneTool.editor ? tab.file ?? '' : '',
          current: _active == tab,
        ),
  ];

  /// The browser before it lists its pages: the one page on screen.
  _Row _browserRow(_ToolTab tab) {
    final url = _browser.currentState?.url ?? '';
    final title = _browser.currentState?.title ?? '';
    return _Row(
      tab,
      _pageName(
        api.PhoneBrowserTab(id: 0, url: url, title: title, active: true),
      ),
      _blank(url) ? '' : shownUrl(url),
      current: _active == tab,
    );
  }

  static bool _blank(String url) => url.isEmpty || url == 'about:blank';

  static String _pageName(api.PhoneBrowserTab page) => _blank(page.url)
      ? 'New tab'
      : page.title.isNotEmpty
      ? page.title
      : shownUrl(page.url);

  Future<void> _tools() => showGrabberSheet<void>(
    context,
    tools: true,
    builder: (sheet) => Theme(
      data: toolTheme(context),
      child: ValueListenableBuilder(
        valueListenable: _revision,
        builder: (context, _, _) {
          final rows = _rows();
          return PhoneFocusRegion(
            child: GrabberSheetBody(
              tools: true,
              children: [
                for (final (index, row) in rows.indexed) ...[
                  if (index > 0) const SizedBox(height: 5.4),
                  _ToolCard(
                    key: ValueKey(
                      '${identityHashCode(row.tab)}-${row.page?.id ?? 0}',
                    ),
                    row: row,
                    onSelect: () {
                      Navigator.pop(sheet);
                      _update(() => _active = row.tab);
                      final page = row.page;
                      if (page != null && !page.active) {
                        _browser.currentState?.selectTab(page.id);
                      }
                    },
                    onRemove: () => _remove(row),
                  ),
                ],
                _NewTools(
                  divided: rows.isNotEmpty,
                  available: _available,
                  onOpen: (tool) {
                    Navigator.pop(sheet);
                    _select(tool, create: true);
                  },
                ),
              ],
            ),
          );
        },
      ),
    ),
  );

  Future<void> _more() {
    final tab = _active;
    if (tab == null) return Future.value();
    final browser = tab.tool == PhoneTool.browser
        ? _browser.currentState
        : null;
    return showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      backgroundColor: KantoColors.of(context).panel,
      barrierColor: const Color(0x6B000000),
      elevation: 0,
      clipBehavior: Clip.hardEdge,
      constraints: BoxConstraints(
        maxHeight: MediaQuery.sizeOf(context).height * .88,
      ),
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
      ),
      // The mock moves only the surface on entry and removes it on close.
      sheetAnimationStyle: AnimationStyle.noAnimation,
      builder: (sheet) => TweenAnimationBuilder<double>(
        tween: Tween(begin: 24, end: 0),
        duration: phoneMotionDuration(context, 220),
        curve: const Cubic(.2, .8, .2, 1),
        builder: (_, offset, child) =>
            Transform.translate(offset: Offset(0, offset), child: child),
        child: Theme(
          data: toolTheme(context),
          child: ValueListenableBuilder(
            valueListenable: _revision,
            builder: (context, _, _) {
              final page = browser?.tabs
                  .where((page) => page.active)
                  .firstOrNull;
              final url = browser?.url;
              return GrabberSheetBody(
                tools: true,
                children: [
                  ...?browser?.moreActions(
                    (label, onTap) => _Action(
                      glyph: label == 'Take control'
                          ? ToolGlyph.globe
                          : ToolGlyph.reload,
                      label: label,
                      onTap: onTap,
                    ),
                  ),
                  if (url != null && !_blank(url)) ...[
                    _Action(
                      glyph: ToolGlyph.copy,
                      label: 'Copy link',
                      onTap: () async {
                        Navigator.pop(sheet);
                        final messenger = ScaffoldMessenger.of(context);
                        try {
                          await Clipboard.setData(ClipboardData(text: url));
                          messenger.showSnackBar(
                            const SnackBar(content: Text('Link copied')),
                          );
                        } catch (_) {
                          messenger.showSnackBar(
                            const SnackBar(
                              content: Text("Couldn't copy the link."),
                            ),
                          );
                        }
                      },
                    ),
                    _Action(
                      glyph: ToolGlyph.externalLink,
                      label: 'Open in system browser',
                      onTap: () async {
                        Navigator.pop(sheet);
                        try {
                          await launchUrl(
                            Uri.parse(url),
                            mode: LaunchMode.externalApplication,
                          );
                        } catch (_) {
                          // The mock has no permanent launch-error slot.
                        }
                      },
                    ),
                  ],
                  _Action(
                    glyph: ToolGlyph.x,
                    label: browser == null ? 'Close ${tab.label}' : 'Close tab',
                    onTap: () {
                      Navigator.pop(sheet);
                      _remove(_Row(tab, '', '', page: page));
                    },
                  ),
                  if (browser?.hasPageKeyboard == true)
                    _Action(
                      glyph: ToolGlyph.code,
                      icon: const WebIcon.keyboard(),
                      label: 'Page keyboard',
                      onTap: () {
                        Navigator.pop(sheet);
                        browser!.togglePageKeyboard();
                      },
                    ),
                ],
              );
            },
          ),
        ),
      ),
    );
  }

  Widget _body(_ToolTab tab) {
    final bridge = widget.bridge;
    return switch (tab.tool) {
      PhoneTool.browser => PhoneBrowser(
        key: _browser,
        visible: _active == tab,
        bridge: bridge,
        machineId: widget.machineId,
        onChanged: () {
          if (mounted) _update(() {});
        },
      ),
      PhoneTool.terminal => PhoneTerminal(
        key: tab.terminal,
        bridge: bridge,
        machineId: widget.machineId,
        chatId: widget.chatId,
      ),
      PhoneTool.editor => PhoneEditor(
        bridge: bridge,
        machineId: widget.machineId,
        chatId: widget.chatId,
        beforeCheckout: _beforeCheckout,
        onDirtyChanged: (dirty) => _update(() => tab.dirty = dirty),
        onFileChanged: (file) => _update(() => tab.file = file),
      ),
      PhoneTool.subagents => PhoneSubagents(
        bridge: bridge,
        machineId: widget.machineId,
        chatId: widget.chatId,
      ),
    };
  }

  /// The top of a tool that does not draw its own.
  Widget? _top() {
    final tab = _active;
    return switch (tab?.tool) {
      null => const ToolTitle('Open a tool'),
      PhoneTool.terminal => ToolTitle(
        tab!.label,
      ),
      PhoneTool.subagents => ToolTitle(tab!.label),
      PhoneTool.browser || PhoneTool.editor => null,
    };
  }

  @override
  Widget build(BuildContext context) {
    final top = _top();
    final browser = _active?.tool == PhoneTool.browser
        ? _browser.currentState
        : null;
    final count = _rows().length;
    return Theme(
      data: toolTheme(context),
      child: PopScope(
        canPop: !_editorDirty || _allowExit,
        onPopInvokedWithResult: (didPop, _) {
          if (!didPop) _leave();
        },
        child: Scaffold(
          backgroundColor: toolCanvas(context),
          body: SafeArea(
            top: false,
            bottom: false,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (top != null) PhoneFocusRegion(child: top),
                Expanded(
                  child: PhoneFocusRegion(
                    autofocus: true,
                    child: _active == null
                        ? _Chooser(available: _available, onOpen: _select)
                        : IndexedStack(
                            index: _open.indexOf(_active!),
                            children: [
                              for (final tab in _open)
                                ExcludeFocus(
                                  key: ObjectKey(tab),
                                  excluding: tab != _active,
                                  child: _body(tab),
                                ),
                            ],
                          ),
                  ),
                ),
                PhoneFocusRegion(
                  child: _ToolBar(
                    web: browser != null,
                    backReady: browser?.canGoBack ?? false,
                    forwardReady: browser?.canGoForward ?? false,
                    count: count,
                    onChat: _leave,
                    onBack: browser?.back,
                    onForward: browser?.forward,
                    onTools: _tools,
                    onMore: _more,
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

/// The New tab page: what to open. Nothing starts until a choice is made.
class _Chooser extends StatelessWidget {
  const _Chooser({required this.available, required this.onOpen});

  final bool Function(PhoneTool) available;
  final ValueChanged<PhoneTool> onOpen;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return ListView(
      padding: const EdgeInsets.symmetric(horizontal: 10.8, vertical: 7.2),
      children: [
        for (final (index, tool) in PhoneTool.values.indexed) ...[
          if (index > 0) const SizedBox(height: 1.8),
          _Unavailable(
            available: available(tool),
            child: InkWell(
              onTap: available(tool) ? () => onOpen(tool) : null,
              borderRadius: BorderRadius.circular(7.2),
              splashFactory: NoSplash.splashFactory,
              highlightColor: colors.hover,
              child: ConstrainedBox(
                constraints: const BoxConstraints(minHeight: 46.8),
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 10.8),
                  child: Row(
                    children: [
                      ToolIcon(
                        tool.glyph,
                        size: 13.5,
                        color: available(tool)
                            ? colors.textPrimary
                            : colors.textMuted,
                      ),
                      const SizedBox(width: 12.6),
                      Expanded(
                        child: Text(
                          tool.label,
                          style: toolText(
                            available(tool)
                                ? colors.textPrimary
                                : colors.textMuted,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ],
      ],
    );
  }
}

/// A greyed-out tool says why when tapped.
class _Unavailable extends StatelessWidget {
  const _Unavailable({required this.available, required this.child});

  final bool available;
  final Widget child;

  @override
  Widget build(BuildContext context) => available
      ? child
      : Tooltip(
          message: _needsProject,
          triggerMode: TooltipTriggerMode.tap,
          child: child,
        );
}

/// The bottom bar on every tool, in fixed places so a thumb learns them: the
/// chat, Back and Forward on a website, the open tools with their count, and
/// More.
class _ToolBar extends StatelessWidget {
  const _ToolBar({
    required this.web,
    required this.backReady,
    required this.forwardReady,
    required this.count,
    required this.onChat,
    required this.onBack,
    required this.onForward,
    required this.onTools,
    required this.onMore,
  });

  final bool web;

  final bool backReady;
  final bool forwardReady;
  final int count;
  final VoidCallback onChat;
  final VoidCallback? onBack;
  final VoidCallback? onForward;
  final VoidCallback onTools;
  final VoidCallback onMore;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final bottom = MediaQuery.paddingOf(context).bottom;
    Widget button(String label, Widget child, VoidCallback? onTap) => Opacity(
      opacity: onTap == null ? .45 : 1,
      child: DefaultTextStyle.merge(
        style: TextStyle(
          color: onTap == null ? colors.textMuted : colors.textPrimary,
        ),
        child: ToolPress(label: label, size: 48, onTap: onTap, child: child),
      ),
    );
    Widget icon(ToolGlyph glyph) => ToolIcon(glyph, size: 19.8, stroke: 1.7);
    final cells = <Widget?>[
      button('Back to chat', icon(ToolGlyph.chat), onChat),
      if (web) ...[
        button('Back', icon(ToolGlyph.back), backReady ? onBack : null),
        button('Forward', icon(ToolGlyph.forward), forwardReady ? onForward : null),
      ] else ...[
        null,
        null,
      ],
      if (count > 0) ...[
        button(
          count == 1 ? 'Tools, 1 open' : 'Tools, $count open',
          _Count(count),
          onTools,
        ),
        button('More', icon(ToolGlyph.more), onMore),
      ],
    ];
    return Material(
      color: toolCanvas(context),
      child: Container(
        constraints: BoxConstraints(minHeight: toolBar + bottom),
        padding: EdgeInsets.fromLTRB(7.2, 1.8, 7.2, bottom),
        decoration: BoxDecoration(
          border: Border(
            top: BorderSide(color: colors.border.withValues(alpha: .7)),
          ),
        ),
        child: Row(
          children: [
            for (var index = 0; index < 5; index++)
              Expanded(
                child: Center(
                  child: index < cells.length ? cells[index] : null,
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _Count extends StatelessWidget {
  const _Count(this.count);
  final int count;

  @override
  Widget build(BuildContext context) {
    final color = DefaultTextStyle.of(context).style.color!;
    return Container(
      constraints: const BoxConstraints(minWidth: 19.8),
      height: 19.8,
      padding: const EdgeInsets.symmetric(horizontal: 3.6),
      decoration: BoxDecoration(
        border: Border.all(color: color, width: 1.53),
        borderRadius: BorderRadius.circular(5.4),
      ),
      child: Center(
        widthFactor: 1,
        child: Text(
          count > 99 ? '99+' : '$count',
          style: toolText(
            color,
            size: 10.8,
            weight: FontWeight.w600,
            height: 1,
          ).copyWith(fontFeatures: const [FontFeature.tabularFigures()]),
        ),
      ),
    );
  }
}

/// How far a sideways drag must go, as a share of the row, to close it.
const _closeShare = .35;

/// One open tool in the Tools sheet; the current one is outlined. Swipe it
/// sideways past 35 % of its width, or tap ×, to close it; a shorter drag
/// springs back and up-down drags scroll the sheet.
class _ToolCard extends StatefulWidget {
  const _ToolCard({
    super.key,
    required this.row,
    required this.onSelect,
    required this.onRemove,
  });

  final _Row row;
  final VoidCallback onSelect;
  final Future<void> Function() onRemove;

  @override
  State<_ToolCard> createState() => _ToolCardState();
}

class _ToolCardState extends State<_ToolCard>
    with SingleTickerProviderStateMixin {
  late final _slide = AnimationController.unbounded(vsync: this);
  double _width = 1;
  bool _leaving = false;

  @override
  void dispose() {
    _slide.dispose();
    super.dispose();
  }

  Duration get _motion => phoneMotionDuration(context, 140);

  Future<void> _lift(double velocity) async {
    final dx = _slide.value;
    if (dx.abs() <= _width * _closeShare) {
      await _slide.animateTo(0, duration: _motion, curve: Curves.ease);
      return;
    }
    setState(() => _leaving = true);
    await _slide.animateTo(dx.sign * _width, duration: _motion);
    await widget.onRemove();
    // Still here: the close was refused (an Editor with unsaved changes).
    if (mounted) {
      _slide.value = 0;
      setState(() => _leaving = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final row = widget.row;
    return LayoutBuilder(
      builder: (context, constraints) {
        _width = constraints.maxWidth;
        return GestureDetector(
          onHorizontalDragUpdate: _leaving
              ? null
              : (drag) => _slide.value += drag.delta.dx,
          onHorizontalDragEnd: _leaving
              ? null
              : (drag) => _lift(drag.primaryVelocity ?? 0),
          onHorizontalDragCancel: () {
            if (!_leaving) _slide.value = 0;
          },
          child: AnimatedBuilder(
            animation: _slide,
            builder: (context, child) {
              final share = (_slide.value.abs() / _width).clamp(0.0, 1.0);
              return Transform.translate(
                offset: Offset(_slide.value, 0),
                child: Opacity(
                  opacity: _leaving ? 1 - share : (1 - share).clamp(.3, 1),
                  child: child,
                ),
              );
            },
            child: Material(
              color: colors.raised,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(12.6),
                side: BorderSide(
                  width: 1.35,
                  color: row.current == true
                      ? colors.textPrimary.withValues(alpha: .55)
                      : Colors.transparent,
                ),
              ),
              child: ConstrainedBox(
                constraints: const BoxConstraints(minHeight: 56),
                child: Row(
                  children: [
                    Expanded(
                      child: Semantics(
                        selected: row.current == true,
                        child: InkWell(
                          onTap: widget.onSelect,
                          borderRadius: BorderRadius.circular(12.6),
                          splashFactory: NoSplash.splashFactory,
                          highlightColor: colors.hover,
                          child: Padding(
                            padding: const EdgeInsets.fromLTRB(
                              10.8,
                              7.2,
                              3.6,
                              7.2,
                            ),
                            child: Row(
                              children: [
                                _IconBox(
                                  glyph: row.tab.tool.glyph,
                                  background: toolCanvas(context),
                                ),
                                const SizedBox(width: 10.8),
                                Expanded(
                                  child: Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.start,
                                    children: [
                                      Text(
                                        row.name,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: toolText(
                                          colors.textPrimary,
                                          weight: FontWeight.w600,
                                        ),
                                      ),
                                      if (row.detail.isNotEmpty) ...[
                                        const SizedBox(height: 1.8),
                                        Text(
                                          row.detail,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: toolText(
                                            colors.textMuted,
                                            size: 11.7,
                                          ),
                                        ),
                                      ],
                                    ],
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                    Padding(
                      padding: const EdgeInsets.only(right: 3.6),
                      child: ToolPress(
                        label: 'Close ${row.name}',
                        size: 48,
                        onTap: _leaving ? null : widget.onRemove,
                        child: ToolIcon(
                          ToolGlyph.x,
                          stroke: 1.8,
                          color: colors.textMuted,
                        ),
                      ),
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
}

class _IconBox extends StatelessWidget {
  const _IconBox({
    required this.glyph,
    required this.background,
    this.size = 32.4,
    this.radius = 9,
    this.icon = 16.2,
    this.color,
  });

  final ToolGlyph glyph;
  final Color background;
  final double size;
  final double radius;
  final double icon;
  final Color? color;

  @override
  Widget build(BuildContext context) => Container(
    width: size,
    height: size,
    alignment: Alignment.center,
    decoration: BoxDecoration(
      color: background,
      borderRadius: BorderRadius.circular(radius),
    ),
    child: ToolIcon(
      glyph,
      size: icon,
      color: color ?? KantoColors.of(context).textSecondary,
    ),
  );
}

/// The four kinds in one compact row, under the open tools.
class _NewTools extends StatelessWidget {
  const _NewTools({
    required this.divided,
    required this.available,
    required this.onOpen,
  });

  final bool divided;
  final bool Function(PhoneTool) available;
  final ValueChanged<PhoneTool> onOpen;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Semantics(
      container: true,
      label: 'Open a new tool',
      child: Container(
        margin: EdgeInsets.only(top: divided ? 12.6 : 0),
        padding: EdgeInsets.only(top: divided ? 10.8 : 0),
        decoration: BoxDecoration(
          border: divided
              ? Border(top: BorderSide(color: colors.border))
              : null,
        ),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            for (final (index, tool) in PhoneTool.values.indexed) ...[
              if (index > 0) const SizedBox(width: 3.6),
              Expanded(
                child: Opacity(
                  opacity: available(tool) ? 1 : .4,
                  child: _Unavailable(
                    available: available(tool),
                    child: InkWell(
                      onTap: available(tool) ? () => onOpen(tool) : null,
                      borderRadius: BorderRadius.circular(10.8),
                      splashFactory: NoSplash.splashFactory,
                      highlightColor: colors.hover,
                      child: ConstrainedBox(
                        constraints: const BoxConstraints(minHeight: 76),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 1.8,
                            vertical: 5.4,
                          ),
                          child: Column(
                            children: [
                              _IconBox(
                                glyph: tool.glyph,
                                background: colors.raised,
                                size: 39.6,
                                radius: 10.8,
                                icon: 18,
                                color: colors.textPrimary,
                              ),
                              const SizedBox(height: 5.4),
                              Text(
                                tool.label,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: toolText(
                                  colors.textSecondary,
                                  size: 10.8,
                                  weight: FontWeight.w500,
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

/// A row of the More sheet: the rare things for the tool on screen.
class _Action extends StatefulWidget {
  const _Action({
    required this.glyph,
    required this.label,
    required this.onTap,
    this.icon,
  });

  final ToolGlyph glyph;
  final String label;
  final VoidCallback? onTap;
  final Widget? icon;

  @override
  State<_Action> createState() => _ActionState();
}

class _ActionState extends State<_Action> {
  bool _hovered = false;
  bool _pressed = false;
  bool _focused = false;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return InkWell(
      onTap: widget.onTap,
      onHover: (value) => setState(() => _hovered = value),
      onHighlightChanged: (value) => setState(() => _pressed = value),
      onFocusChange: (value) => setState(() => _focused = value),
      mouseCursor: widget.onTap == null
          ? SystemMouseCursors.basic
          : SystemMouseCursors.click,
      hoverColor: Colors.transparent,
      focusColor: Colors.transparent,
      borderRadius: BorderRadius.circular(12),
      splashFactory: NoSplash.splashFactory,
      highlightColor: Colors.transparent,
      child: AnimatedContainer(
        duration: phoneMotionDuration(context, 120),
        curve: Curves.ease,
        constraints: const BoxConstraints(minHeight: 52),
        padding: const EdgeInsets.symmetric(horizontal: 12),
        decoration: BoxDecoration(
          color: widget.onTap != null && (_hovered || _pressed)
              ? colors.hover
              : Colors.transparent,
          borderRadius: BorderRadius.circular(12),
        ),
        foregroundDecoration: BoxDecoration(
          borderRadius: BorderRadius.circular(12),
          border: _focused
              ? Border.all(
                  color: colors.textPrimary,
                  width: 2,
                  strokeAlign: BorderSide.strokeAlignOutside,
                )
              : Border.all(color: Colors.transparent, width: 2),
        ),
        child: Opacity(
          opacity: widget.onTap == null ? .45 : 1,
          child: Row(
            children: [
              widget.icon ??
                  ToolIcon(
                    widget.glyph,
                    size: 20,
                    stroke: 1.7,
                    color: colors.textSecondary,
                  ),
              const SizedBox(width: 14),
              Expanded(
                child: Text(
                  widget.label,
                  style: toolText(colors.textPrimary, size: 15),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
