import 'package:flutter/material.dart';

import '../color_tokens.dart';

/// The empty chat: the heading and an optional hint, centred in the chat layer
/// as the web's `MobileGreeting` does (25px heading, 13px muted hint). When the
/// space is shorter than the greeting, as with the keyboard open, it scrolls
/// instead of overflowing.
class Greeting extends StatelessWidget {
  const Greeting({super.key, this.hint});

  final String? hint;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return LayoutBuilder(
      builder: (context, constraints) => SingleChildScrollView(
        child: ConstrainedBox(
          constraints: BoxConstraints(minHeight: constraints.maxHeight),
          child: Center(
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 32),
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 340),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text(
                      'How can I help with this repo?',
                      textAlign: TextAlign.center,
                      style: TextStyle(
                        color: colors.textPrimary,
                        fontSize: 25,
                        height: 1.12,
                        letterSpacing: -0.875,
                        fontWeight: FontWeight.w500,
                      ),
                    ),
                    if (hint != null) ...[
                      const SizedBox(height: 12),
                      ConstrainedBox(
                        constraints: const BoxConstraints(maxWidth: 275),
                        child: Text(
                          hint!,
                          textAlign: TextAlign.center,
                          style: TextStyle(
                            color: colors.textMuted,
                            fontSize: 13,
                            height: 20 / 13,
                          ),
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
