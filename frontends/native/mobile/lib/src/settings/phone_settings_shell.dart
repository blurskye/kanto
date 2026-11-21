import 'package:flutter/material.dart';

import '../color_tokens.dart';
import '../icons.dart';
import '../rust/api.dart' as api;
import 'phone_preferences.dart';

Color phoneSettingsBackground(BuildContext context) =>
    KantoColors.of(context).canvas;

const phoneSettingsEase = Cubic(.22, 1, .36, 1);

bool phoneSettingsReducedMotion(BuildContext context) =>
    switch (PhonePreferencesScope.maybeOf(context)?.value?.motion) {
      api.PhoneMotion.reduced => true,
      api.PhoneMotion.full => false,
      _ => MediaQuery.disableAnimationsOf(context),
    };

/// Matches the web's phone detail translateX timeline.
class PhoneSettingsRoute<T> extends PageRouteBuilder<T> {
  PhoneSettingsRoute({
    required WidgetBuilder builder,
    required bool reducedMotion,
  }) : super(
         transitionDuration: Duration(milliseconds: reducedMotion ? 0 : 150),
         reverseTransitionDuration: Duration(
           milliseconds: reducedMotion ? 0 : 150,
         ),
         pageBuilder: (context, animation, secondaryAnimation) =>
             builder(context),
         transitionsBuilder: (context, animation, secondaryAnimation, child) =>
             SlideTransition(
               position: Tween(begin: const Offset(1, 0), end: Offset.zero)
                   .animate(
                     CurvedAnimation(
                       parent: animation,
                       curve: phoneSettingsEase,
                     ),
                   ),
               child: SlideTransition(
                 position: Tween(begin: Offset.zero, end: const Offset(-.24, 0))
                     .animate(
                       CurvedAnimation(
                         parent: secondaryAnimation,
                         curve: phoneSettingsEase,
                       ),
                     ),
                 child: child,
               ),
             ),
       );
}

/// The phone settings header, shared by the index and detail pages.
class PhoneSettingsHeader extends StatelessWidget
    implements PreferredSizeWidget {
  const PhoneSettingsHeader({
    super.key,
    this.title,
    this.search,
    this.backTooltip = 'Back',
    this.backgroundColor,
    this.showBorder = true,
    this.referenceStyle = false,
  });

  final String? title;
  final Widget? search;
  final String backTooltip;
  final Color? backgroundColor;
  final bool showBorder;
  final bool referenceStyle;

  @override
  Size get preferredSize => const Size.fromHeight(57);

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return AppBar(
      backgroundColor: backgroundColor ?? phoneSettingsBackground(context),
      foregroundColor: colors.textPrimary,
      surfaceTintColor: Colors.transparent,
      elevation: 0,
      scrolledUnderElevation: 0,
      toolbarHeight: 56,
      leadingWidth: referenceStyle ? 62 : 51,
      leading: Padding(
        padding: EdgeInsets.only(left: referenceStyle ? 11 : 0, right: 7),
        child: IconButton(
          tooltip: backTooltip,
          padding: EdgeInsets.zero,
          icon: const WebIcon.back(size: 18),
          onPressed: () => Navigator.of(context).maybePop(),
        ),
      ),
      titleSpacing: 0,
      actions: search == null ? null : const [SizedBox(width: 11)],
      title:
          search ??
          Text(
            title!,
            style: const TextStyle(
              fontSize: 15,
              fontWeight: FontWeight.w600,
              letterSpacing: -.2,
            ),
          ),
      bottom: showBorder
          ? PreferredSize(
              preferredSize: Size.zero,
              child: Divider(height: 1, thickness: 1, color: colors.border),
            )
          : null,
      shape: showBorder ? null : const Border(),
    );
  }
}

/// A bordered group of full-width settings rows.
class PhoneSettingsCard extends StatelessWidget {
  const PhoneSettingsCard({
    super.key,
    required this.children,
    this.iconRows = false,
  });

  final List<Widget> children;
  final bool iconRows;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Container(
      clipBehavior: Clip.antiAlias,
      decoration: BoxDecoration(
        color: colors.panel,
        border: Border.all(color: colors.border),
        borderRadius: BorderRadius.circular(13),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (var i = 0; i < children.length; i++) ...[
            if (i > 0)
              Divider(
                height: 1,
                thickness: 1,
                indent: iconRows ? 45 : 11,
                endIndent: iconRows ? 0 : 11,
                color: colors.border,
              ),
            children[i],
          ],
        ],
      ),
    );
  }
}

/// The raised segmented choices used in phone settings.
class PhoneSettingsChoices<T> extends StatelessWidget {
  const PhoneSettingsChoices({
    super.key,
    required this.value,
    required this.options,
    required this.onChanged,
    this.fontSize = 14,
    this.referenceStyle = false,
    this.segmentSpacing = 0,
    this.groupPadding = 2,
    this.letterSpacing,
  });

  final T value;
  final List<(T, String)> options;
  final ValueChanged<T> onChanged;
  final double fontSize;
  final bool referenceStyle;
  final double segmentSpacing;
  final double groupPadding;
  final double? letterSpacing;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Align(
      alignment: Alignment.centerLeft,
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Container(
          padding: EdgeInsets.all(groupPadding),
          decoration: BoxDecoration(
            color: colors.raised,
            borderRadius: BorderRadius.circular(8),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            spacing: segmentSpacing,
            children: [
              for (final (option, label) in options)
                Semantics(
                  selected: value == option,
                  child: TextButton(
                    style: TextButton.styleFrom(
                      foregroundColor: value == option
                          ? colors.textPrimary
                          : colors.textMuted,
                      backgroundColor: value == option
                          ? colors.selected
                          : Colors.transparent,
                      minimumSize: Size(referenceStyle ? 0 : 44, 44),
                      padding: const EdgeInsets.symmetric(horizontal: 9),
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      visualDensity: VisualDensity.standard,
                      animationDuration: Duration(
                        milliseconds: phoneSettingsReducedMotion(context)
                            ? 0
                            : 150,
                      ),
                      textStyle: Theme.of(context).textTheme.labelLarge
                          ?.copyWith(
                            fontSize: fontSize,
                            letterSpacing:
                                letterSpacing ?? (referenceStyle ? 0 : null),
                          ),
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(6),
                      ),
                    ),
                    onPressed: () => onChanged(option),
                    child: Text(label),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

/// A compact section label with the mock's phone spacing.
class PhoneSettingsSection extends StatelessWidget {
  const PhoneSettingsSection({
    super.key,
    required this.title,
    required this.child,
    this.action,
    this.referenceStyle = false,
  });

  final String title;
  final Widget child;
  final Widget? action;
  final bool referenceStyle;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: const EdgeInsets.only(bottom: 26),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: referenceStyle
                ? const EdgeInsets.fromLTRB(9, 4, 0, 7)
                : const EdgeInsets.fromLTRB(9, 6, 0, 10),
            child: Row(
              children: [
                Expanded(
                  child: Text(
                    title,
                    style: TextStyle(
                      color: colors.textMuted,
                      fontSize: 11,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
                ?action,
              ],
            ),
          ),
          child,
        ],
      ),
    );
  }
}
