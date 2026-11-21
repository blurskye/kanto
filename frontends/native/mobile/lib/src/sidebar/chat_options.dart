import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../composer/choice_page.dart' show ComposerActionToast;
import '../grabber_sheet.dart';
import '../rust/api.dart' as api;
import '../settings/phone_preferences.dart';
import 'sidebar_icons.dart';
import 'sidebar_parts.dart';

/// What a held chat row's sheet chose.
sealed class ChatChoice {
  const ChatChoice();
}

final class RenameChat extends ChatChoice {
  const RenameChat();
}

final class DeleteChat extends ChatChoice {
  const DeleteChat();
}

final class MoveChat extends ChatChoice {
  const MoveChat(this.projectId);
  final int projectId;
}

/// What a held bot row's sheet chose.
enum BotChoice { edit, remove }

/// The held chat's sheet: Rename, Move and Delete. Move turns the sheet into
/// the list of projects, with Back.
Future<ChatChoice?> showChatSheet(
  BuildContext context, {
  required api.ChatSummary chat,
  required List<api.ProjectGroup> projects,
  required int? projectId,
}) => showGrabberSheet<ChatChoice>(
  context,
  builder: (_) =>
      _ChatSheet(chat: chat, projects: projects, projectId: projectId),
);

/// The held bot's sheet: Edit and Remove.
Future<BotChoice?> showBotSheet(BuildContext context, api.BotInfo bot) =>
    showGrabberSheet<BotChoice>(
      context,
      builder: (sheet) => _SheetBody(
        title: bot.name,
        children: [
          _SheetOption(
            glyph: SidebarGlyph.edit,
            label: 'Edit',
            onTap: () => Navigator.pop(sheet, BotChoice.edit),
          ),
          _SheetOption(
            glyph: SidebarGlyph.trash,
            label: 'Remove',
            danger: true,
            onTap: () => Navigator.pop(sheet, BotChoice.remove),
          ),
        ],
      ),
    );

class _ChatSheet extends StatefulWidget {
  const _ChatSheet({
    required this.chat,
    required this.projects,
    required this.projectId,
  });

  final api.ChatSummary chat;
  final List<api.ProjectGroup> projects;
  final int? projectId;

  @override
  State<_ChatSheet> createState() => _ChatSheetState();
}

class _ChatSheetState extends State<_ChatSheet> {
  bool _moving = false;

  @override
  Widget build(BuildContext context) {
    final title = widget.chat.title;
    if (_moving) {
      return _SheetBody(
        title: 'Move $title',
        children: [
          for (final project in widget.projects)
            _SheetOption(
              glyph: SidebarGlyph.folder,
              label: project.title,
              onTap: project.projectId == widget.projectId
                  ? null
                  : () => Navigator.pop(context, MoveChat(project.projectId!)),
            ),
          if (widget.projects.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 36, horizontal: 18),
              child: Center(
                child: Text(
                  'No projects yet',
                  style: drawerStyle(
                    KantoColors.of(context).textMuted,
                    size: 13.5,
                  ),
                ),
              ),
            ),
          _SheetOption(
            glyph: SidebarGlyph.back,
            label: 'Back',
            onTap: () => setState(() => _moving = false),
          ),
        ],
      );
    }
    return _SheetBody(
      title: title,
      children: [
        _SheetOption(
          glyph: SidebarGlyph.edit,
          label: 'Rename',
          onTap: () => Navigator.pop(context, const RenameChat()),
        ),
        _SheetOption(
          glyph: SidebarGlyph.folder,
          label: 'Move',
          onTap: () => setState(() => _moving = true),
        ),
        _SheetOption(
          glyph: SidebarGlyph.trash,
          label: 'Delete',
          danger: true,
          onTap: () => Navigator.pop(context, const DeleteChat()),
        ),
      ],
    );
  }
}

class _SheetBody extends StatelessWidget {
  const _SheetBody({required this.title, required this.children});

  final String title;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return GrabberSheetBody(
      children: [
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 7.2, horizontal: 12.6),
          child: Text(
            title,
            style: drawerStyle(
              colors.textPrimary,
              size: 14.4,
              weight: FontWeight.w600,
            ),
          ),
        ),
        ...children,
      ],
    );
  }
}

class _SheetOption extends StatelessWidget {
  const _SheetOption({
    required this.glyph,
    required this.label,
    required this.onTap,
    this.danger = false,
  });

  final SidebarGlyph glyph;
  final String label;

  /// Null leaves the option shown but not pressable (the chat's own project).
  final VoidCallback? onTap;
  final bool danger;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final ink = danger ? colors.danger : colors.textSecondary;
    return Opacity(
      opacity: onTap == null ? .45 : 1,
      child: DrawerTap(
        onTap: onTap,
        radius: 10.8,
        pressed: colors.selected,
        label: label,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 56),
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 9, horizontal: 12.6),
            child: Row(
              children: [
                SidebarIcon(glyph, color: ink),
                const SizedBox(width: 12.6),
                Expanded(
                  child: Text(
                    label,
                    style: drawerStyle(
                      ink,
                      size: 12.6,
                      weight: FontWeight.w600,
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

/// Carries out a held chat's choice. Returns the new title, an empty string
/// after deletion, or null when nothing changed.
Future<String?> applyChatChoice(
  BuildContext context, {
  required ChatChoice choice,
  required KantoBridge bridge,
  required String machineId,
  required api.ChatSummary chat,
  required int? projectId,
}) async {
  final toast = ComposerActionToast.forRoute(context);
  toast.clear();
  switch (choice) {
    case RenameChat():
      return showDialog<String>(
        context: context,
        builder: (_) => _ChatMutationDialog(
          chat: chat,
          rename: true,
          save: (title) => bridge.editChat(
            machineId,
            chat.id,
            chat.title,
            projectId,
            title,
            0,
          ),
        ),
      );
    case MoveChat(projectId: final target):
      final route = ModalRoute.of(context);
      try {
        await bridge.moveChat(machineId, chat.id, target, projectId);
        toast.clear();
        return chat.title;
      } catch (_) {
        if (context.mounted && (route?.isCurrent ?? true)) {
          toast.show(context, "Couldn't move the chat. Try again.");
        }
        return null;
      }
    case DeleteChat():
      final route = ModalRoute.of(context);
      final int lastMessage;
      try {
        lastMessage = await bridge.chatLastMessage(machineId, chat.id);
      } catch (_) {
        if (context.mounted && (route?.isCurrent ?? true)) {
          toast.show(context, "Couldn't delete the chat. Try again.");
        }
        return null;
      }
      if (!context.mounted || !(route?.isCurrent ?? true)) return null;
      if (PhonePreferencesScope.maybeOf(context)?.value?.confirmDelete == false) {
        try {
          await bridge.editChat(machineId, chat.id, chat.title, projectId, null, lastMessage);
          toast.clear();
          return '';
        } catch (_) {
          if (context.mounted && (route?.isCurrent ?? true)) {
            toast.show(context, "Couldn't delete the chat. Try again.");
          }
          return null;
        }
      }
      return showDialog<String>(
        context: context,
        builder: (_) => _ChatMutationDialog(
          chat: chat,
          rename: false,
          save: (_) => bridge.editChat(
            machineId,
            chat.id,
            chat.title,
            projectId,
            null,
            lastMessage,
          ),
        ),
      );
  }
}

class _ChatMutationDialog extends StatefulWidget {
  const _ChatMutationDialog({
    required this.chat,
    required this.rename,
    required this.save,
  });

  final api.ChatSummary chat;
  final bool rename;
  final Future<void> Function(String title) save;

  @override
  State<_ChatMutationDialog> createState() => _ChatMutationDialogState();
}

class _ChatMutationDialogState extends State<_ChatMutationDialog> {
  final _toast = ComposerActionToast();
  late String _title = widget.chat.title;
  bool _busy = false;

  @override
  void dispose() {
    _toast.clear();
    super.dispose();
  }

  Future<void> _save() async {
    final title = _title.trim();
    if (_busy || (widget.rename && title.isEmpty)) return;
    _toast.clear();
    setState(() => _busy = true);
    try {
      await widget.save(title);
    } catch (_) {
      if (!mounted || ModalRoute.of(context)?.isCurrent != true) return;
      setState(() => _busy = false);
      _toast.show(
        context,
        widget.rename
            ? "Couldn't rename the chat. Try again."
            : "Couldn't delete the chat. Try again.",
      );
      return;
    }
    if (!mounted || ModalRoute.of(context)?.isCurrent != true) return;
    Navigator.pop(context, widget.rename ? title : '');
  }

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: !_busy,
    child: AlertDialog(
      title: Text(
        widget.rename ? 'Rename chat' : 'Delete ${widget.chat.title}?',
      ),
      content: widget.rename
          ? TextFormField(
              initialValue: _title,
              autofocus: true,
              readOnly: _busy,
              maxLength: 80,
              decoration: const InputDecoration(labelText: 'Name'),
              onChanged: (value) {
                _title = value;
                _toast.clear();
              },
              onFieldSubmitted: (_) => _save(),
            )
          : const Text(
              'This chat and its messages will be permanently deleted.',
            ),
      actions: [
        TextButton(
          onPressed: _busy ? null : () => Navigator.pop(context),
          child: const Text('Cancel'),
        ),
        TextButton(
          onPressed: _busy ? null : _save,
          child: Text(widget.rename ? 'Save' : 'Delete'),
        ),
      ],
    ),
  );
}
