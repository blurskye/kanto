import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../color_tokens.dart';
import '../icons.dart';
import '../phone_motion.dart';
import 'answer_quote.dart';
import 'attached_files.dart';

/// The phone composer (`components/desktop/composer`, phone branch): a 26px
/// pill with the message field, and under it one row with "+" on the left and
/// dictation and Send (or Stop while a run is active) on the right. The pill is
/// 104px tall with one line of text, as on the web.
class Composer extends StatefulWidget {
  const Composer({
    super.key,
    required this.text,
    required this.running,
    required this.stopping,
    required this.sending,
    required this.onChanged,
    required this.onSend,
    required this.onStop,
    required this.onOpenSheet,
    required this.maxFieldHeight,
    this.sendOnEnter = false,
    this.accessLabel,
    this.onAccess,
    this.attachments,
    this.onPasteFiles,
    this.pasteFiles = true,
    this.quoteChips,
    this.quoteNote,
    this.maxDraftHeight = double.infinity,
    this.hasAttachments = false,
    this.dictation,
    this.question,
    this.maxQuestionHeight = 460,
  });

  /// The tallest the field grows before it scrolls. The chat screen sets it from
  /// the room left above the keyboard, since a Scaffold body does not see that.
  final double maxFieldHeight;

  /// Whether the keyboard's Enter key sends the message. Otherwise it makes a new line.
  final bool sendOnEnter;
  final String? accessLabel;
  final VoidCallback? onAccess;
  final Widget? attachments;
  final Future<void> Function(Future<List<ClipboardFile>>)? onPasteFiles;
  final bool pasteFiles;
  final Widget? quoteChips;
  final Widget? quoteNote;
  final double maxDraftHeight;
  final bool hasAttachments;
  final Widget? dictation;
  final Widget? question;
  final double maxQuestionHeight;

  final TextEditingController text;
  final bool running;
  final bool stopping;
  final bool sending;
  final ValueChanged<String> onChanged;
  final VoidCallback onSend;
  final VoidCallback onStop;

  /// Null until the message sheet exists; the "+" then shows as unavailable.
  final VoidCallback? onOpenSheet;

  @override
  State<Composer> createState() => _ComposerState();
}

class _ComposerState extends State<Composer> {
  final _editorFocus = FocusNode();
  final _link = LayerLink();
  final _overlay = OverlayPortalController();
  bool _dismissed = false;
  bool _pasting = false;
  late String _draft;

  String get _plainText => widget.quoteChips == null
      ? widget.text.text
      : withoutQuotePositions(widget.text.text);

  bool get _completions {
    final draft = _plainText.trimLeft().toLowerCase();
    return widget.question == null &&
        !_dismissed &&
        draft.startsWith('/') &&
        !RegExp(r'\s').hasMatch(draft) &&
        '/plan'.startsWith(draft);
  }

  bool get _composing =>
      widget.text.value.composing.isValid &&
      !widget.text.value.composing.isCollapsed;

  @override
  void initState() {
    super.initState();
    _draft = widget.text.text;
    widget.text.addListener(_draftChanged);
    _overlay.show();
  }

  @override
  void didUpdateWidget(Composer oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.text != widget.text) {
      oldWidget.text.removeListener(_draftChanged);
      widget.text.addListener(_draftChanged);
      _draft = widget.text.text;
      _dismissed = false;
    }
  }

  void _draftChanged() {
    final controller = widget.text;
    final selection = controller.selection;
    if (widget.quoteChips != null &&
        selection.isValid &&
        selection.isCollapsed &&
        !_composing) {
      final count = controller.text.length - _plainText.length;
      if (selection.extentOffset < count) {
        controller.selection = TextSelection.collapsed(offset: count);
      }
    }
    setState(() {
      if (_draft != widget.text.text) _dismissed = false;
      _draft = widget.text.text;
    });
  }

  void _complete() {
    if (_composing) return;
    final prefix = widget.text.text.substring(
      0,
      widget.text.text.length - _plainText.length,
    );
    final text = '$prefix/plan ';
    widget.text.value = TextEditingValue(
      text: text,
      selection: TextSelection.collapsed(offset: text.length),
    );
    widget.onChanged(widget.text.text);
    _editorFocus.requestFocus();
  }

  void _send() {
    if (!_composing &&
        widget.question == null &&
        !widget.sending &&
        (widget.text.text.trim().isNotEmpty ||
            widget.hasAttachments ||
            widget.quoteChips != null)) {
      widget.onSend();
    }
  }

  bool get _filePaste =>
      widget.pasteFiles && defaultTargetPlatform == TargetPlatform.android &&
      widget.onPasteFiles != null && widget.question == null;

  void _paste(SelectionChangedCause cause, [EditableTextState? editable]) {
    if (!_filePaste || _pasting || _composing) return;
    _pasting = true;
    final controller = widget.text;
    final value = controller.value;
    final acquisition = readClipboardFiles();
    final upload = widget.onPasteFiles!(acquisition.then((clip) => clip?.files ?? const []));
    unawaited(() async {
      try {
        final clip = await acquisition;
        if (!mounted || controller != widget.text || value != controller.value) return;
        if (clip == null && editable != null && editable.mounted) {
          await editable.pasteText(cause);
        } else {
          final text = clip == null ? (await Clipboard.getData(Clipboard.kTextPlain))?.text : clip.text;
          if (!mounted || controller != widget.text || value != controller.value || text == null) return;
          final selection = value.selection;
          final start = selection.isValid ? selection.start : value.text.length;
          final end = selection.isValid ? selection.end : start;
          controller.value = TextEditingValue(
            text: value.text.replaceRange(start, end, text),
            selection: TextSelection.collapsed(offset: start + text.length),
          );
          widget.onChanged(controller.text);
        }
      } finally {
        await upload;
        _pasting = false;
      }
    }());
  }

  Widget _pasteMenu(BuildContext context, EditableTextState editable) {
    final items = editable.contextMenuButtonItems
        .where((item) => item.type != ContextMenuButtonType.paste).toList();
    final pasteIndex = editable.contextMenuButtonItems.indexWhere((item) => item.type == ContextMenuButtonType.paste);
    items.insert(pasteIndex < 0 ? items.length : pasteIndex,
      ContextMenuButtonItem(
        type: ContextMenuButtonType.paste,
        onPressed: () {
          editable.hideToolbar();
          _paste(SelectionChangedCause.toolbar, editable);
        },
      ),
    );
    return AdaptiveTextSelectionToolbar.buttonItems(
      anchors: editable.contextMenuAnchors,
      buttonItems: items,
    );
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (widget.question != null) return KeyEventResult.ignored;
    if (_composing) return KeyEventResult.skipRemainingHandlers;
    if (event is KeyUpEvent) return KeyEventResult.ignored;
    final key = event.logicalKey;
    final keyboard = HardwareKeyboard.instance;
    if (keyboard.isAltPressed) return KeyEventResult.ignored;
    if (_filePaste && key == LogicalKeyboardKey.keyV &&
        keyboard.isControlPressed && !keyboard.isShiftPressed && !keyboard.isMetaPressed) {
      if (event is KeyDownEvent) _paste(SelectionChangedCause.keyboard);
      return KeyEventResult.handled;
    }
    if (_completions && !keyboard.isControlPressed && !keyboard.isMetaPressed) {
      if (key == LogicalKeyboardKey.arrowDown ||
          key == LogicalKeyboardKey.arrowUp) {
        return KeyEventResult.handled;
      }
      if (key == LogicalKeyboardKey.escape) {
        setState(() => _dismissed = true);
        return KeyEventResult.handled;
      }
      if (key == LogicalKeyboardKey.tab ||
          key == LogicalKeyboardKey.enter &&
              !keyboard.isShiftPressed &&
              _plainText.trim().toLowerCase() != '/plan') {
        if (event is KeyDownEvent) _complete();
        return KeyEventResult.handled;
      }
    }
    final sendKey = widget.sendOnEnter
        ? !keyboard.isControlPressed && !keyboard.isMetaPressed
        : keyboard.isControlPressed || keyboard.isMetaPressed;
    if (key == LogicalKeyboardKey.enter &&
        !keyboard.isShiftPressed &&
        sendKey) {
      if (event is KeyDownEvent) _send();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  @override
  void dispose() {
    widget.text.removeListener(_draftChanged);
    _editorFocus.dispose();
    super.dispose();
  }

  Widget _suggestion(BuildContext context, double width) {
    if (!_completions) return const SizedBox.shrink();
    final colors = KantoColors.of(context);
    return Positioned(
      width: width,
      child: CompositedTransformFollower(
        link: _link,
        showWhenUnlinked: false,
        targetAnchor: Alignment.topLeft,
        followerAnchor: Alignment.bottomLeft,
        offset: const Offset(0, -8),
        child: Semantics(
          label: 'Slash commands',
          child: Container(
            padding: const EdgeInsets.all(4),
            decoration: BoxDecoration(
              color: colors.panel,
              border: Border.all(color: colors.border),
              borderRadius: BorderRadius.circular(12),
              boxShadow: const [
                BoxShadow(
                  color: Color(0x3d000000),
                  offset: Offset(0, 16),
                  blurRadius: 38,
                ),
              ],
            ),
            child: Semantics(
              selected: true,
              button: true,
              child: Material(
                color: Colors.transparent,
                child: InkWell(
                  key: const ValueKey('slash-plan'),
                  onTap: _complete,
                  canRequestFocus: false,
                  mouseCursor: SystemMouseCursors.click,
                  borderRadius: BorderRadius.circular(8),
                  // The mock selects on pointer entry; press keeps that paint.
                  hoverColor: Colors.transparent,
                  highlightColor: Colors.transparent,
                  splashFactory: NoSplash.splashFactory,
                  child: AnimatedContainer(
                    duration: phoneMotionDuration(context, 120),
                    curve: Curves.ease,
                    constraints: const BoxConstraints(minHeight: 44),
                    padding: const EdgeInsets.symmetric(
                      horizontal: 10,
                      vertical: 8,
                    ),
                    decoration: BoxDecoration(
                      color: colors.selected,
                      borderRadius: BorderRadius.circular(8),
                    ),
                    child: Row(
                      children: [
                        Text(
                          '/plan',
                          style: TextStyle(
                            color: colors.textPrimary,
                            fontSize: 13,
                            fontWeight: FontWeight.w500,
                            height: 21 / 13,
                          ),
                        ),
                        const SizedBox(width: 8),
                        Text(
                          '<request>',
                          style: TextStyle(
                            color: colors.textMuted,
                            fontSize: 12,
                            height: 21 / 12,
                          ),
                        ),
                        const SizedBox(width: 8),
                        Expanded(
                          child: Text(
                            'Inspect the project and propose a plan without editing files.',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            textAlign: TextAlign.right,
                            style: TextStyle(
                              color: colors.textMuted,
                              fontSize: 12,
                              height: 21 / 12,
                            ),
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
      ),
    );
  }

  Widget _quoteDraft(Widget field) {
    final chips = widget.quoteChips;
    if (chips == null) return field;
    final inline = _plainText.isEmpty;
    return ConstrainedBox(
      constraints: BoxConstraints(maxHeight: widget.maxDraftHeight),
      child: SingleChildScrollView(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            ?widget.quoteNote,
            Flex(
              direction: inline ? Axis.horizontal : Axis.vertical,
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: inline
                  ? CrossAxisAlignment.center
                  : CrossAxisAlignment.stretch,
              children: [
                Flexible(flex: 4, child: chips),
                Flexible(child: field),
              ],
            ),
          ],
        ),
      ),
    );
  }

  Widget _resize(BuildContext context, {required Widget child}) =>
      phoneReducedMotion(context)
      ? child
      : AnimatedSize(
          duration: const Duration(milliseconds: 220),
          curve: phoneEaseOut,
          alignment: Alignment.bottomCenter,
          child: child,
        );

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return SafeArea(
      top: false,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(13, 8, 13, 7),
        child: LayoutBuilder(
          builder: (context, constraints) => OverlayPortal(
            controller: _overlay,
            overlayChildBuilder: (context) =>
                _suggestion(context, constraints.maxWidth),
            child: CompositedTransformTarget(
              link: _link,
              child: Focus(
                onKeyEvent: _key,
                child: _resize(
                  context,
                  child: Container(
                    constraints: const BoxConstraints(minHeight: 96),
                    padding: const EdgeInsets.fromLTRB(16, 12, 10, 6),
                    decoration: BoxDecoration(
                      color: colors.content,
                      border: Border.all(color: colors.border),
                      borderRadius: BorderRadius.circular(24),
                    ),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        if (widget.question case final question?)
                          ConstrainedBox(
                            constraints: BoxConstraints(
                              maxHeight: widget.maxQuestionHeight,
                            ),
                            child: SingleChildScrollView(child: question),
                          )
                        else ...[
                          ?widget.attachments,
                          _quoteDraft(
                            ConstrainedBox(
                              constraints: BoxConstraints(
                                minHeight: 22,
                                maxHeight: widget.maxFieldHeight,
                              ),
                              child: TextField(
                                key: const ValueKey('composer-field'),
                                contextMenuBuilder: _filePaste
                                    ? _pasteMenu
                                    : (context, editable) => AdaptiveTextSelectionToolbar.editableText(editableTextState: editable),
                                controller: widget.text,
                                focusNode: _editorFocus,
                                minLines: 1,
                                maxLines: null,
                                keyboardType: TextInputType.multiline,
                                textInputAction: widget.sendOnEnter
                                    ? TextInputAction.send
                                    : TextInputAction.newline,
                                // Keep IME ownership until submission has checked it.
                                onEditingComplete: () {},
                                onSubmitted: widget.sendOnEnter
                                    ? (_) {
                                        if (_completions &&
                                            _plainText.trim().toLowerCase() !=
                                                '/plan') {
                                          _complete();
                                        } else {
                                          _send();
                                        }
                                      }
                                    : null,
                                textCapitalization:
                                    TextCapitalization.sentences,
                                onChanged: widget.onChanged,
                                strutStyle: const StrutStyle(
                                  fontSize: 13,
                                  height: 22 / 13,
                                  forceStrutHeight: true,
                                ),
                                style: TextStyle(
                                  color: colors.textPrimary,
                                  fontSize: 13,
                                  height: 22 / 13,
                                ),
                                decoration: InputDecoration(
                                  hintText: widget.quoteChips == null
                                      ? (widget.running
                                            ? 'Queue for after the run'
                                            : 'Message')
                                      : null,
                                  hintStyle: TextStyle(
                                    color: colors.textSecondary,
                                    fontSize: 13,
                                    height: 22 / 13,
                                  ),
                                  border: InputBorder.none,
                                  enabledBorder: InputBorder.none,
                                  focusedBorder: InputBorder.none,
                                  disabledBorder: InputBorder.none,
                                  filled: false,
                                  isDense: true,
                                  isCollapsed: true,
                                  contentPadding: EdgeInsets.zero,
                                ),
                              ),
                            ),
                          ),
                        ],
                        const SizedBox(height: 6),
                        Row(
                          children: [
                            _CircleButton(
                              key: const ValueKey('composer-sheet-button'),
                              label: 'Message composer',
                              fill: colors.raised,
                              onPressed: widget.onOpenSheet,
                              child: const WebIcon.plus(size: 16),
                            ),
                            const SizedBox(width: 10),
                            Expanded(
                              child: widget.accessLabel == null
                                  ? const SizedBox.shrink()
                                  : InkWell(
                                      onTap: widget.onAccess,
                                      borderRadius: BorderRadius.circular(8),
                                      child: Padding(
                                        padding: const EdgeInsets.symmetric(
                                          horizontal: 6,
                                        ),
                                        child: SizedBox(
                                          height: 44,
                                          child: Row(
                                            children: [
                                              Flexible(
                                                child: Text(
                                                  widget.accessLabel!,
                                                  overflow:
                                                      TextOverflow.ellipsis,
                                                  style: TextStyle(
                                                    color: colors.textSecondary,
                                                    fontSize: 11,
                                                  ),
                                                ),
                                              ),
                                              const SizedBox(width: 4),
                                              Icon(
                                                Icons.expand_more,
                                                size: 12,
                                                color: colors.textSecondary,
                                              ),
                                            ],
                                          ),
                                        ),
                                      ),
                                    ),
                            ),
                            const SizedBox(width: 10),
                            if (widget.question == null) ?widget.dictation,
                            ValueListenableBuilder<TextEditingValue>(
                              valueListenable: widget.text,
                              builder: (context, value, _) {
                                final hasDraft =
                                    widget.question == null &&
                                    (value.text.trim().isNotEmpty ||
                                        widget.hasAttachments ||
                                        widget.quoteChips != null);
                                final canSend = hasDraft && !widget.sending;
                                final stop = _CircleButton(
                                  key: const ValueKey('stop-button'),
                                  label: 'Stop generating',
                                  fill: hasDraft
                                      ? colors.raised
                                      : colors.textPrimary,
                                  iconColor: hasDraft
                                      ? colors.textPrimary
                                      : colors.textInverse,
                                  onPressed: widget.stopping
                                      ? null
                                      : widget.onStop,
                                  child: WebIcon.stop(size: hasDraft ? 16 : 18),
                                );
                                if (widget.running && !hasDraft) return stop;
                                return Row(
                                  mainAxisSize: MainAxisSize.min,
                                  spacing: 8,
                                  children: [
                                    if (widget.running) stop,
                                    _CircleButton(
                                      key: const ValueKey('send-button'),
                                      label: widget.running
                                          ? 'Queue for after the run'
                                          : 'Send message',
                                      fill: canSend
                                          ? colors.textPrimary
                                          : colors.raised,
                                      iconColor: canSend
                                          ? colors.textInverse
                                          : colors.textMuted,
                                      onPressed: canSend ? widget.onSend : null,
                                      child: const WebIcon.send(size: 16),
                                    ),
                                  ],
                                );
                              },
                            ),
                          ],
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// A 44px circle with a centred icon. A disabled control keeps its fill and
/// only mutes its icon, as the web's send button does.
class _CircleButton extends StatelessWidget {
  const _CircleButton({
    super.key,
    required this.label,
    required this.fill,
    required this.onPressed,
    required this.child,
    this.iconColor,
  });

  final String label;
  final Color fill;
  final VoidCallback? onPressed;
  final Widget child;
  final Color? iconColor;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final color =
        iconColor ??
        (onPressed == null ? colors.textMuted : colors.textPrimary);
    return Semantics(
      button: true,
      enabled: onPressed != null,
      label: label,
      child: InkWell(
        onTap: onPressed,
        customBorder: const CircleBorder(),
        highlightColor: colors.hover,
        child: DecoratedBox(
          decoration: BoxDecoration(color: fill, shape: BoxShape.circle),
          child: SizedBox.square(
            dimension: 44,
            child: IconTheme.merge(
              data: IconThemeData(color: color),
              child: DefaultTextStyle.merge(
                style: TextStyle(color: color),
                child: Center(child: child),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
