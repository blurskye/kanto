import 'package:flutter/material.dart';

import 'rust/api.dart' as api;
import 'settings/phone_preferences.dart';

/// The same effective motion preference used by the web's AppearanceStyle.
bool phoneReducedMotion(BuildContext context) =>
    switch (PhonePreferencesScope.maybeOf(context)?.value?.motion) {
      api.PhoneMotion.reduced => true,
      api.PhoneMotion.full => false,
      _ => MediaQuery.disableAnimationsOf(context),
    };

Duration phoneMotionDuration(BuildContext context, int milliseconds) =>
    phoneReducedMotion(context)
    ? Duration.zero
    : Duration(milliseconds: milliseconds);

const phoneEaseOut = Cubic(.22, 1, .36, 1);
const phoneEaseIn = Cubic(.4, 0, 1, 1);
const phoneDrawerEase = Cubic(.333333, 1, .666667, 1);

/// Web dialogs fade over 180ms and rise/scale over 220ms; exit takes 150ms.
Future<T?> showPhoneDialog<T>({
  required BuildContext context,
  required WidgetBuilder builder,
}) {
  final navigator = Navigator.of(context, rootNavigator: true);
  final themes = InheritedTheme.capture(from: context, to: navigator.context);
  return navigator.push<T>(
    _PhoneDialogRoute<T>(
      duration: phoneMotionDuration(context, 220),
      reverseDuration: phoneMotionDuration(context, 150),
      barrierLabel: MaterialLocalizations.of(context).modalBarrierDismissLabel,
      pageBuilder: (context, _, _) =>
          themes.wrap(SafeArea(child: Builder(builder: builder))),
    ),
  );
}

class _PhoneDialogRoute<T> extends RawDialogRoute<T> {
  _PhoneDialogRoute({
    required Duration duration,
    required this.reverseDuration,
    required super.barrierLabel,
    required super.pageBuilder,
  }) : super(
         barrierDismissible: true,
         barrierColor: const Color(0x99000000),
         transitionDuration: duration,
         transitionBuilder: (context, animation, _, child) {
           final leaving = animation.status == AnimationStatus.reverse;
           final progress = leaving
               ? 1 - phoneEaseIn.transform(1 - animation.value)
               : phoneEaseOut.transform(animation.value);
           final opacity = leaving
               ? progress
               : phoneEaseOut.transform(
                   (animation.value * 220 / 180).clamp(0, 1),
                 );
           return Opacity(
             opacity: opacity,
             child: Transform.translate(
               offset: Offset(0, 4 * (1 - progress)),
               child: Transform.scale(
                 scale: .98 + .02 * progress,
                 child: child,
               ),
             ),
           );
         },
       );

  final Duration reverseDuration;
  @override
  Duration get reverseTransitionDuration => reverseDuration;
}

/// A bottom picker uses the web's slide curve, not Material's sheet curve.
Future<T?> showPhoneSheet<T>({
  required BuildContext context,
  required WidgetBuilder builder,
  int milliseconds = 220,
  int reverseMilliseconds = 180,
  Curve curve = phoneEaseOut,
  Color? backgroundColor,
  Color barrierColor = const Color(0x99000000),
}) {
  final navigator = Navigator.of(context);
  final themes = InheritedTheme.capture(from: context, to: navigator.context);
  return navigator.push<T>(
    _PhoneSheetRoute<T>(
      duration: phoneMotionDuration(context, milliseconds),
      reverseDuration: phoneMotionDuration(context, reverseMilliseconds),
      barrierLabel: MaterialLocalizations.of(context).modalBarrierDismissLabel,
      barrierColor: barrierColor,
      pageBuilder: (context, animation, _) => themes.wrap(
        Align(
          alignment: Alignment.bottomCenter,
          child: Padding(
            padding: EdgeInsets.only(
              bottom: MediaQuery.viewInsetsOf(context).bottom,
            ),
            child: SlideTransition(
              position:
                  Tween<Offset>(
                    begin: const Offset(0, 1),
                    end: Offset.zero,
                  ).animate(
                    CurvedAnimation(
                      parent: animation,
                      curve: curve,
                      reverseCurve: curve.flipped,
                    ),
                  ),
              child: Material(
                color: backgroundColor ?? Theme.of(context).colorScheme.surface,
                borderRadius: const BorderRadius.vertical(
                  top: Radius.circular(16),
                ),
                clipBehavior: Clip.antiAlias,
                child: Builder(builder: builder),
              ),
            ),
          ),
        ),
      ),
      transitionBuilder: (context, animation, _, child) => child,
    ),
  );
}

class _PhoneSheetRoute<T> extends RawDialogRoute<T> {
  _PhoneSheetRoute({
    required Duration duration,
    required this.reverseDuration,
    required super.barrierLabel,
    required super.barrierColor,
    required super.pageBuilder,
    required super.transitionBuilder,
  }) : super(barrierDismissible: true, transitionDuration: duration);

  final Duration reverseDuration;
  @override
  Duration get reverseTransitionDuration => reverseDuration;
}

/// Height disclosures retain their content through the closing animation.
class PhoneCollapse extends StatefulWidget {
  const PhoneCollapse({super.key, required this.open, required this.child});
  final bool open;
  final Widget child;

  @override
  State<PhoneCollapse> createState() => _PhoneCollapseState();
}

class _PhoneCollapseState extends State<PhoneCollapse>
    with SingleTickerProviderStateMixin {
  late final _animation = AnimationController(
    vsync: this,
    value: widget.open ? 1 : 0,
  );

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _update();
  }

  @override
  void didUpdateWidget(PhoneCollapse oldWidget) {
    super.didUpdateWidget(oldWidget);
    _update();
  }

  void _update() {
    _animation.animateTo(
      widget.open ? 1 : 0,
      duration: phoneMotionDuration(context, 180),
    );
  }

  @override
  void dispose() {
    _animation.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: _animation,
    child: widget.child,
    builder: (context, child) {
      double progress(double value) => widget.open
          ? phoneEaseOut.transform(value)
          : 1 - phoneEaseIn.transform(1 - value);
      return Offstage(
        offstage: _animation.value == 0,
        child: IgnorePointer(
          ignoring: !widget.open,
          child: ExcludeSemantics(
            excluding: !widget.open,
            child: ClipRect(
              child: Align(
                alignment: Alignment.topCenter,
                heightFactor: progress(_animation.value),
                child: Opacity(
                  opacity: progress((_animation.value * 180 / 150).clamp(0, 1)),
                  child: child,
                ),
              ),
            ),
          ),
        ),
      );
    },
  );
}

/// Web's rise/drop entrance, including staggered search results.
class PhoneAppear extends StatelessWidget {
  const PhoneAppear({
    super.key,
    required this.child,
    this.milliseconds = 220,
    this.animate = true,
    this.delay = 0,
    this.offset = const Offset(0, 6),
  });
  final Widget child;
  final int milliseconds;
  final bool animate;
  final int delay;
  final Offset offset;

  @override
  Widget build(BuildContext context) => TweenAnimationBuilder<double>(
    tween: Tween(
      begin: !animate || phoneReducedMotion(context) ? 1 : 0,
      end: 1,
    ),
    duration: phoneMotionDuration(context, milliseconds + delay),
    curve: Interval(delay / (milliseconds + delay), 1, curve: phoneEaseOut),
    child: child,
    builder: (context, value, child) => Opacity(
      opacity: value,
      child: Transform.translate(offset: offset * (1 - value), child: child),
    ),
  );
}

/// Phone panels slide from the right without Material's zoom or fade.
Route<void> phonePanelRoute(
  BuildContext context, {
  required WidgetBuilder builder,
  int milliseconds = 150,
  Curve curve = phoneEaseOut,
}) => PageRouteBuilder<void>(
  transitionDuration: phoneMotionDuration(context, milliseconds),
  reverseTransitionDuration: phoneMotionDuration(context, milliseconds),
  pageBuilder: (context, animation, secondaryAnimation) => builder(context),
  transitionsBuilder: (context, animation, secondaryAnimation, child) =>
      SlideTransition(
        position: Tween<Offset>(begin: const Offset(1, 0), end: Offset.zero)
            .animate(
              CurvedAnimation(
                parent: animation,
                curve: curve,
                reverseCurve: curve.flipped,
              ),
            ),
        child: child,
      ),
);
