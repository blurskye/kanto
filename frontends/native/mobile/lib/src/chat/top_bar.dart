import 'package:flutter/material.dart';

import '../color_tokens.dart';
import '../icons.dart';

/// Phone chat heading with navigation, new chat and tools controls.
///
/// A null callback marks a control that is not available yet. It keeps its
/// place and shows muted, as the web shows an unavailable control.
class PhoneTopBar extends StatelessWidget {
  const PhoneTopBar({
    super.key,
    required this.title,
    required this.onMenu,
    required this.onNewChat,
    required this.onWorkspace,
    this.projectTitle,
  });

  final String title;
  final String? projectTitle;
  final VoidCallback? onMenu;
  final VoidCallback? onNewChat;
  final VoidCallback? onWorkspace;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        color: colors.chatCanvas,
        border: Border(bottom: BorderSide(color: colors.border)),
      ),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(10, 4, 10, 4),
        child: Row(
          children: [
            _HeaderButton(
              label: 'Open navigation',
              onPressed: onMenu,
              child: const WebIcon.menu(size: 16),
            ),
            const SizedBox(width: 4),
            Expanded(
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 4),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        color: colors.textSecondary,
                        fontSize: 13,
                        height: 18 / 13,
                        fontWeight: FontWeight.w500,
                      ),
                    ),
                    if (projectTitle != null)
                      Text(
                        projectTitle!,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          color: colors.textMuted,
                          fontSize: 10,
                          height: 14 / 10,
                        ),
                      ),
                  ],
                ),
              ),
            ),
            const SizedBox(width: 4),
            _HeaderButton(
              label: 'New chat',
              onPressed: onNewChat,
              child: const WebIcon.plus(size: 16),
            ),
            const SizedBox(width: 4),
            _HeaderButton(
              label: 'Open workspace',
              onPressed: onWorkspace,
              child: const WebIcon.panel(size: 16),
            ),
          ],
        ),
      ),
    );
  }
}

/// A 44px square control with a 14px radius, neutral pressed fill, no ripple.
class _HeaderButton extends StatelessWidget {
  const _HeaderButton({
    required this.label,
    required this.onPressed,
    required this.child,
  });

  final String label;
  final VoidCallback? onPressed;
  final Widget child;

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
        borderRadius: BorderRadius.circular(14),
        highlightColor: colors.hover,
        child: SizedBox.square(
          dimension: 44,
          child: DefaultTextStyle.merge(
            style: TextStyle(color: color),
            child: Center(child: child),
          ),
        ),
      ),
    );
  }
}
