import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';

import '../settings/phone_preferences.dart';

import '../color_tokens.dart';
import '../workspace/tool_style.dart' show codeFontFamily;
import '../icons.dart';
import '../phone_motion.dart';
import '../rust/api.dart';
import 'answer_quote.dart';

/// Phone transcript typography.
const double bodySize = 14;
const double bodyHeight = 1.8;

/// The person's own message, on the right, in a raised card.
class UserMessage extends StatelessWidget {
  const UserMessage({super.key, required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final message = QuotedMessage.parse(text);
    return Align(
      alignment: Alignment.centerRight,
      child: LayoutBuilder(
        builder: (context, constraints) => ConstrainedBox(
          constraints: BoxConstraints(maxWidth: constraints.maxWidth * 0.95),
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: colors.raised,
              borderRadius: BorderRadius.circular(17),
            ),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 11),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  for (final quote in message.quotes)
                    Padding(
                      padding: const EdgeInsets.only(bottom: 4),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        spacing: 4,
                        children: [
                          QuoteChip(quote: quote),
                          if (quote.note.isNotEmpty)
                            SelectableText(
                              quote.note,
                              style: TextStyle(
                                color: colors.textPrimary,
                                fontSize: bodySize,
                                height: 1.65,
                              ),
                            ),
                        ],
                      ),
                    ),
                  if (message.text.isNotEmpty)
                    SelectableText(
                      message.text,
                      style: TextStyle(
                        color: colors.textPrimary,
                        fontSize: bodySize,
                        height: 1.65,
                      ),
                    ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// The assistant's answer as Markdown, then its copy and fork actions. Raw HTML
/// is never rendered and links are shown as text, not opened.
class AssistantMessage extends StatelessWidget {
  const AssistantMessage({
    super.key,
    required this.text,
    this.shift = 0,
    this.onFork,
    this.onQuote,
  });

  final VoidCallback? onFork;
  final ValueChanged<String>? onQuote;

  final String text;

  /// Moves the answer sideways. A reply right under a folded group sits 2px
  /// further right than other replies, as on the web.
  final double shift;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = KantoColors.of(context);
    final body = TextStyle(
      color: colors.textPrimary,
      fontSize: bodySize,
      height: bodyHeight,
    );
    final copyAllowed =
        PhonePreferencesScope.maybeOf(context)?.value?.clipboardCopy ?? true;
    // The code size is relative to the 12px the app has always used.
    final codeSize = PhonePreferencesScope.maybeOf(context)?.value?.codeSize;
    final codeScale = (codeSize ?? 12) / 12;
    final sheet = MarkdownStyleSheet.fromTheme(theme).copyWith(
      p: body,
      h1: body.copyWith(
        fontSize: 24,
        fontWeight: FontWeight.w600,
        height: 1.25,
      ),
      h2: body.copyWith(fontSize: 20, fontWeight: FontWeight.w600, height: 1.3),
      h3: body.copyWith(fontSize: 17, fontWeight: FontWeight.w600, height: 1.4),
      h4: body.copyWith(fontSize: 16, fontWeight: FontWeight.w600),
      a: TextStyle(
        color: colors.link,
        decoration: TextDecoration.underline,
        decorationColor: colors.link,
      ),
      // Inline code is 0.88em on a raised chip.
      code: TextStyle(
        fontFamily: codeFontFamily(context),
        fontSize: bodySize * 0.88 * codeScale,
        color: colors.textPrimary,
        backgroundColor: colors.raised,
      ),
      codeblockDecoration: BoxDecoration(
        color: colors.panel,
        border: Border.all(color: colors.border),
        borderRadius: BorderRadius.circular(10),
      ),
      codeblockPadding: const EdgeInsets.symmetric(
        horizontal: 15,
        vertical: 13,
      ),
      blockquote: TextStyle(color: colors.textSecondary),
      blockquoteDecoration: BoxDecoration(
        border: Border(left: BorderSide(color: colors.border)),
      ),
      blockquotePadding: const EdgeInsets.only(left: 16),
      listBullet: TextStyle(color: colors.textMuted),
      listIndent: 24,
      blockSpacing: 12,
    );
    final quote = onQuote;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 2),
          child: Transform.translate(
            offset: Offset(shift, 0),
            child: quote == null
                ? MarkdownBody(data: text, selectable: true, styleSheet: sheet)
                : MarkdownBody(
                    data: text,
                    selectable: true,
                    styleSheet: sheet,
                    contextMenuBuilder: (context, editable) =>
                        answerQuoteToolbar(context, editable, quote),
                  ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.only(top: 12),
          child: Row(
            children: [
              if (copyAllowed) ...[
                _MessageAction(
                  label: 'Copy response',
                  icon: const WebIcon.copy(),
                  onPressed: () => Clipboard.setData(ClipboardData(text: text)),
                ),
                const SizedBox(width: 2),
              ],
              if (onFork != null)
                _MessageAction(
                  label: 'Fork chat',
                  icon: const Icon(Icons.account_tree_outlined, size: 14),
                  onPressed: onFork,
                ),
            ],
          ),
        ),
      ],
    );
  }
}

/// A 44px square message action with a 16px icon. Unavailable actions keep
/// their place and show muted, as the web does while a fork is not possible.
class _MessageAction extends StatelessWidget {
  const _MessageAction({
    required this.label,
    required this.icon,
    required this.onPressed,
  });

  final String label;
  final Widget icon;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final color = onPressed == null ? colors.textMuted : colors.textSecondary;
    return Semantics(
      button: true,
      enabled: onPressed != null,
      label: label,
      child: InkWell(
        onTap: onPressed,
        borderRadius: BorderRadius.circular(8),
        highlightColor: colors.hover,
        child: SizedBox.square(
          dimension: 44,
          child: IconTheme.merge(
            data: IconThemeData(color: color),
            child: DefaultTextStyle.merge(
              style: TextStyle(color: color),
              child: Center(child: icon),
            ),
          ),
        ),
      ),
    );
  }
}

/// Provider reasoning. Collapsed by default; tapping shows the full received text.
class ThinkingBlock extends StatefulWidget {
  const ThinkingBlock({super.key, required this.text, required this.streaming});

  final String text;
  final bool streaming;

  @override
  State<ThinkingBlock> createState() => _ThinkingBlockState();
}

class _ThinkingBlockState extends State<ThinkingBlock>
    with SingleTickerProviderStateMixin {
  late final _shimmer = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 1400),
  );

  bool get _reducedMotion =>
      MediaQuery.disableAnimationsOf(context) || phoneReducedMotion(context);

  void _updateShimmer() {
    if (widget.streaming && !_reducedMotion) {
      if (!_shimmer.isAnimating) _shimmer.repeat();
    } else {
      _shimmer.stop();
      _shimmer.value = 0;
    }
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _updateShimmer();
  }

  @override
  void didUpdateWidget(covariant ThinkingBlock oldWidget) {
    super.didUpdateWidget(oldWidget);
    _updateShimmer();
  }

  @override
  void dispose() {
    _shimmer.dispose();
    super.dispose();
  }

  /// The user's choice for this block, or null to follow the phone's setting.
  ({bool savedDefault, bool open})? _choice;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = KantoColors.of(context);
    final preferences = PhonePreferencesScope.maybeOf(context)?.value;
    final expand = preferences?.expandReasoning ?? false;
    final choice = _choice;
    final open = choice == null
        ? widget.streaming || expand
        : choice.savedDefault == expand
        ? choice.open
        : expand;
    final label = TextStyle(
      fontFamily: theme.textTheme.bodySmall?.fontFamily,
      fontSize: 13,
      color: colors.textSecondary,
      fontWeight: FontWeight.w500,
    );
    final copyAllowed = preferences?.clipboardCopy ?? true;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        InkWell(
          borderRadius: BorderRadius.circular(4),
          mouseCursor: SystemMouseCursors.click,
          onTap: () =>
              setState(() => _choice = (savedDefault: expand, open: !open)),
          child: SizedBox(
            height: 44,
            child: AnimatedBuilder(
              animation: _shimmer,
              builder: (context, _) {
                final text = Text(
                  widget.streaming ? 'Thinking' : 'Thought',
                  style: label,
                );
                final animate = widget.streaming && !_reducedMotion;
                final elapsed =
                    (_shimmer.lastElapsedDuration?.inMicroseconds ?? 0) / 1000;
                return Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    if (widget.streaming) ...[
                      ExcludeSemantics(
                        child: SizedBox.square(
                          dimension: 13,
                          child: Wrap(
                            spacing: 2,
                            runSpacing: 2,
                            children: List.generate(9, (index) {
                              final time = elapsed - index * 70;
                              final phase = (time % 650) / 650;
                              // CSS pixel: .13 at 0/70/100%, 1 at 30%.
                              final pulse = phase < .3
                                  ? Curves.easeInOut.transform(phase / .3)
                                  : phase < .7
                                  ? 1 -
                                        Curves.easeInOut.transform(
                                          (phase - .3) / .4,
                                        )
                                  : 0.0;
                              return Opacity(
                                opacity: animate && time >= 0
                                    ? .13 + .87 * pulse
                                    : .14,
                                child: SizedBox.square(
                                  dimension: 3,
                                  child: ColoredBox(color: colors.textPrimary),
                                ),
                              );
                            }),
                          ),
                        ),
                      ),
                      const SizedBox(width: 7),
                    ],
                    if (animate)
                      ShaderMask(
                        blendMode: BlendMode.srcIn,
                        shaderCallback: (bounds) =>
                            LinearGradient(
                              colors: [
                                colors.textMuted,
                                colors.textPrimary,
                                colors.textMuted,
                              ],
                              stops: const [.35, .5, .65],
                              tileMode: TileMode.repeated,
                            ).createShader(
                              Rect.fromLTWH(
                                bounds.width * 2 * _shimmer.value,
                                0,
                                bounds.width * 2,
                                bounds.height,
                              ),
                            ),
                        child: text,
                      )
                    else
                      text,
                  ],
                );
              },
            ),
          ),
        ),
        PhoneCollapse(
          open: open,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Container(
                width: double.infinity,
                margin: const EdgeInsets.only(left: 15, top: 8),
                padding: const EdgeInsets.only(left: 12),
                decoration: BoxDecoration(
                  border: Border(left: BorderSide(color: colors.border)),
                ),
                child: MarkdownBody(
                  data: widget.text,
                  selectable: true,
                  styleSheet: MarkdownStyleSheet.fromTheme(theme).copyWith(
                    code: MarkdownStyleSheet.fromTheme(
                      theme,
                    ).code?.copyWith(fontFamily: codeFontFamily(context)),
                    p: TextStyle(
                      color: colors.textSecondary,
                      fontSize: 13,
                      height: 1.55,
                    ),
                    strong: TextStyle(
                      color: colors.textSecondary,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ),
              if (copyAllowed && widget.text.trim().isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(left: 15, top: 4),
                  child: _MessageAction(
                    label: 'Copy reasoning',
                    icon: const WebIcon.copy(),
                    onPressed: () =>
                        Clipboard.setData(ClipboardData(text: widget.text)),
                  ),
                ),
            ],
          ),
        ),
      ],
    );
  }
}

/// A quiet line between messages: a stop or a compaction marker.
class NoticeLine extends StatelessWidget {
  const NoticeLine({super.key, required this.text, required this.kind});

  final String text;
  final NoticeKind kind;

  @override
  Widget build(BuildContext context) {
    if (kind == NoticeKind.error) return const SizedBox.shrink();
    final color = KantoColors.of(context).textSecondary;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Text(
        text,
        textAlign: kind == NoticeKind.compaction
            ? TextAlign.center
            : TextAlign.start,
        style: Theme.of(context).textTheme.bodySmall?.copyWith(color: color),
      ),
    );
  }
}

/// A problem shown plainly under the app bar. Dismissed by the owner, not by time.
class ProblemBanner extends StatelessWidget {
  const ProblemBanner({
    super.key,
    required this.message,
    required this.onRetry,
  });

  final String message;
  final VoidCallback? onRetry;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = KantoColors.of(context);
    return Material(
      color: colors.panel,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(14, 8, 8, 8),
        child: Row(
          children: [
            Icon(Icons.error_outline_rounded, size: 18, color: colors.danger),
            const SizedBox(width: 10),
            Expanded(
              child: Text(
                message,
                style: theme.textTheme.bodySmall?.copyWith(
                  color: colors.textPrimary,
                ),
              ),
            ),
            if (onRetry != null)
              TextButton(onPressed: onRetry, child: const Text('Retry')),
          ],
        ),
      ),
    );
  }
}
