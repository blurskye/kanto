import 'package:flutter/material.dart';

import 'color_tokens.dart';

/// The phone's bottom sheet, after the web's `components/mobile/sheet.rs`: a
/// grabber, no title bar and no Cancel row. Tap outside, Back or a drag down
/// closes it. The drawer's held-row sheets and the tools panel's sheets share
/// it; [tools] sizes it as the tools panel's (`data-variant=tools`).
Future<T?> showGrabberSheet<T>(
  BuildContext context, {
  required WidgetBuilder builder,
  bool tools = false,
}) {
  final colors = KantoColors.of(context);
  return showModalBottomSheet<T>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    backgroundColor: tools ? colors.panel : colors.raised,
    barrierColor: tools ? const Color(0x6B000000) : const Color(0x66000000),
    elevation: 0,
    constraints: BoxConstraints(
      maxHeight: MediaQuery.sizeOf(context).height * (tools ? .88 : .9),
    ),
    shape: RoundedRectangleBorder(
      borderRadius: const BorderRadius.vertical(top: Radius.circular(18)),
      side: tools ? BorderSide.none : BorderSide(color: colors.border),
    ),
    builder: builder,
  );
}

/// A sheet's scrolling body: the grabber, then [children].
class GrabberSheetBody extends StatelessWidget {
  const GrabberSheetBody({
    super.key,
    required this.children,
    this.tools = false,
  });

  final List<Widget> children;

  /// The tools panel's spacing (see [showGrabberSheet]).
  final bool tools;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return SingleChildScrollView(
      padding: EdgeInsets.fromLTRB(
        10.8,
        7.2,
        10.8,
        (tools ? 12.6 : 7.2) + MediaQuery.paddingOf(context).bottom,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Center(
            child: Container(
              width: 32.4,
              height: 4.5,
              margin: EdgeInsets.only(bottom: tools ? 10.8 : 3.6),
              decoration: BoxDecoration(
                color: colors.textMuted.withValues(alpha: tools ? .5 : .7),
                borderRadius: BorderRadius.circular(2.7),
              ),
            ),
          ),
          ...children,
        ],
      ),
    );
  }
}
