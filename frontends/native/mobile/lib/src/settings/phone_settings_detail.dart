import 'dart:async';

import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../icons.dart';
import '../rust/api.dart' as api;
import 'phone_settings_shell.dart' show PhoneSettingsHeader;

/// Keeps the last good value while retrying a failed settings read.
class SettingsRead<T> {
  T? value;
  Timer? _retry;
  int _generation = 0;

  Future<void> load(Future<T> Function() read, void Function() onValue) {
    cancel();
    final generation = _generation;
    var delay = 1;

    Future<void> attempt() async {
      try {
        final next = await read();
        if (generation != _generation) return;
        value = next;
      } catch (_) {
        if (generation != _generation) return;
        _retry = Timer(Duration(seconds: delay), attempt);
        delay = (delay * 2).clamp(1, 16);
        return;
      }
      onValue();
    }

    return attempt();
  }

  void cancel({bool clear = false}) {
    _generation++;
    _retry?.cancel();
    if (clear) value = null;
  }
}

/// The phone detail layout. Feature pages own their data and actions.
class PhoneSettingsDetail extends StatelessWidget {
  const PhoneSettingsDetail({
    super.key,
    required this.title,
    required this.children,
    this.onRefresh,
    this.machinePicker,
    this.topPadding = 14,
    this.surfaceColor,
    this.headerBorder = true,
    this.referenceStyle = false,
  });

  final String title;
  final List<Widget> children;
  final Future<void> Function()? onRefresh;
  final Widget? machinePicker;
  final double topPadding;
  final Color? surfaceColor;
  final bool headerBorder;
  final bool referenceStyle;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final background = surfaceColor ?? colors.canvas;
    final theme = Theme.of(context);
    final shape = RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(8),
    );
    final buttonStyle = ButtonStyle(
      minimumSize: const WidgetStatePropertyAll(Size(44, 44)),
      padding: const WidgetStatePropertyAll(
        EdgeInsets.symmetric(horizontal: 12),
      ),
      shape: WidgetStatePropertyAll(shape),
      tapTargetSize: surfaceColor == null && !referenceStyle
          ? null
          : MaterialTapTargetSize.shrinkWrap,
      textStyle: WidgetStatePropertyAll(
        theme.textTheme.labelLarge?.copyWith(
          fontSize: 13,
          fontWeight: referenceStyle ? FontWeight.w400 : null,
          letterSpacing: surfaceColor == null && !referenceStyle ? null : 0,
        ),
      ),
    );
    return Theme(
      data: theme.copyWith(
        scaffoldBackgroundColor: background,
        textTheme: surfaceColor == null && !referenceStyle
            ? theme.textTheme
            : theme.textTheme.apply(letterSpacingFactor: 0),
        inputDecorationTheme: InputDecorationTheme(
          isDense: true,
          filled: false,
          contentPadding: const EdgeInsets.symmetric(
            horizontal: 12,
            vertical: 12,
          ),
          constraints: const BoxConstraints(minHeight: 44),
          border: OutlineInputBorder(
            borderRadius: BorderRadius.circular(10),
            borderSide: BorderSide(color: colors.border),
          ),
          enabledBorder: OutlineInputBorder(
            borderRadius: BorderRadius.circular(10),
            borderSide: BorderSide(color: colors.border),
          ),
        ),
        outlinedButtonTheme: OutlinedButtonThemeData(
          style: buttonStyle.copyWith(
            foregroundColor: WidgetStatePropertyAll(colors.textPrimary),
            side: WidgetStatePropertyAll(BorderSide(color: colors.border)),
          ),
        ),
        filledButtonTheme: FilledButtonThemeData(
          style: buttonStyle.copyWith(
            backgroundColor: WidgetStatePropertyAll(colors.textPrimary),
            foregroundColor: WidgetStatePropertyAll(background),
          ),
        ),
      ),
      child: Scaffold(
        backgroundColor: background,
        appBar: PhoneSettingsHeader(
          title: title,
          backTooltip: 'Back to settings',
          backgroundColor: surfaceColor,
          showBorder: headerBorder,
          referenceStyle: referenceStyle,
        ),
        body: SafeArea(
          child: Column(
            children: [
              if (machinePicker != null)
                Container(
                  padding: const EdgeInsets.fromLTRB(11, 7, 11, 7),
                  decoration: BoxDecoration(
                    border: Border(bottom: BorderSide(color: colors.border)),
                  ),
                  child: machinePicker,
                ),
              Expanded(
                child: onRefresh == null
                    ? _list()
                    : RefreshIndicator(onRefresh: onRefresh!, child: _list()),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _list() => ListView(
    physics: const AlwaysScrollableScrollPhysics(),
    padding: EdgeInsets.fromLTRB(11, topPadding, 11, 24),
    children: children,
  );
}

class PhoneSettingsMachinePicker extends StatefulWidget {
  const PhoneSettingsMachinePicker({
    super.key,
    required this.bridge,
    required this.value,
    required this.onChanged,
    this.referenceStyle = false,
    this.fontSize = 14,
    this.machines,
  });

  final List<api.MachineSummary>? machines;
  final bool referenceStyle;
  final double fontSize;
  final KantoBridge bridge;
  final String? value;
  final ValueChanged<String>? onChanged;

  @override
  State<PhoneSettingsMachinePicker> createState() =>
      _PhoneSettingsMachinePickerState();
}

class _PhoneSettingsMachinePickerState
    extends State<PhoneSettingsMachinePicker> {
  final _machines = SettingsRead<List<api.MachineSummary>>();

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(PhoneSettingsMachinePicker oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        (oldWidget.machines == null) != (widget.machines == null)) {
      _machines.cancel(clear: true);
      _load();
    }
  }

  void _load() {
    if (widget.machines == null) {
      _machines.load(widget.bridge.pairedMachines, () => setState(() {}));
    }
  }

  @override
  void dispose() {
    _machines.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final machines =
        widget.machines ?? _machines.value ?? const <api.MachineSummary>[];
    return DropdownButtonFormField<String>(
      key: ValueKey(widget.value),
      initialValue: machines.any((machine) => machine.id == widget.value)
          ? widget.value
          : null,
      isExpanded: true,
      style: Theme.of(context).textTheme.bodyMedium?.copyWith(
        color: colors.textPrimary,
        fontSize: widget.fontSize,
        letterSpacing: widget.referenceStyle ? 0 : null,
      ),
      icon: widget.referenceStyle && machines.length < 2
          ? const SizedBox.shrink()
          : const Icon(Icons.keyboard_arrow_down, size: 18),
      decoration: InputDecoration(
        hintText: 'Choose a machine',
        contentPadding: EdgeInsets.symmetric(
          horizontal: widget.referenceStyle ? 11 : 12,
          vertical: 10,
        ),
        isDense: true,
        constraints: widget.referenceStyle
            ? const BoxConstraints.tightFor(height: 44)
            : const BoxConstraints(minHeight: 44),
        border: OutlineInputBorder(borderRadius: BorderRadius.circular(10)),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(10),
          borderSide: BorderSide(color: colors.border),
        ),
      ),
      items: [
        for (final machine in machines)
          DropdownMenuItem(value: machine.id, child: Text(machine.label)),
      ],
      onChanged: widget.onChanged == null
          ? null
          : (value) {
              if (value != null) widget.onChanged!(value);
            },
    );
  }
}

class PhoneSettingsSection extends StatelessWidget {
  const PhoneSettingsSection({
    super.key,
    required this.title,
    required this.child,
    this.action,
    this.referenceStyle = false,
    this.titleSize = 11,
    this.bottomSpacing = 26,
  });

  final String title;
  final Widget child;
  final Widget? action;
  final bool referenceStyle;
  final double titleSize;
  final double bottomSpacing;

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.only(bottom: bottomSpacing),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: referenceStyle
              ? const EdgeInsets.fromLTRB(9, 4, 0, 7)
              : const EdgeInsets.fromLTRB(9, 6, 0, 10),
          child: Wrap(
            alignment: WrapAlignment.spaceBetween,
            crossAxisAlignment: WrapCrossAlignment.center,
            spacing: 8,
            runSpacing: 6,
            children: [
              Text(
                title,
                style: TextStyle(
                  color: KantoColors.of(context).textMuted,
                  fontSize: titleSize,
                  fontWeight: FontWeight.w500,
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

class PhoneSettingsCard extends StatelessWidget {
  const PhoneSettingsCard({
    super.key,
    required this.children,
    this.dividerIndent = 11,
  });

  final List<Widget> children;
  final double dividerIndent;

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
          for (var index = 0; index < children.length; index++) ...[
            if (index > 0)
              Divider(
                height: 1,
                indent: dividerIndent,
                endIndent: 11,
                color: colors.border,
              ),
            children[index],
          ],
        ],
      ),
    );
  }
}

class PhoneSettingsTile extends StatelessWidget {
  const PhoneSettingsTile({
    super.key,
    required this.title,
    this.subtitle,
    this.icon,
    this.iconWidget,
    this.trailing,
    this.referenceStyle = false,
    this.padding = const EdgeInsets.symmetric(horizontal: 11, vertical: 9),
    this.minimumHeight = 44,
    this.onTap,
  });

  final String title;
  final EdgeInsets padding;
  final double minimumHeight;
  final String? subtitle;
  final IconData? icon;
  final Widget? iconWidget;
  final bool referenceStyle;
  final Widget? trailing;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return InkWell(
      onTap: onTap,
      child: Padding(
        padding: padding,
        child: ConstrainedBox(
          constraints: BoxConstraints(minHeight: minimumHeight),
          child: Row(
            children: [
              if (icon != null || iconWidget != null) ...[
                Container(
                  width: 27,
                  height: 27,
                  decoration: BoxDecoration(
                    color: colors.raised,
                    borderRadius: BorderRadius.circular(8),
                  ),
                  child: IconTheme(
                    data: IconThemeData(size: 16, color: colors.textPrimary),
                    child: Center(
                      child:
                          iconWidget ??
                          Icon(icon, size: 18, color: colors.textSecondary),
                    ),
                  ),
                ),
                const SizedBox(width: 10),
              ],
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      title,
                      style: TextStyle(
                        color: colors.textPrimary,
                        fontSize: 13,
                        height: 1.5,
                        fontWeight: referenceStyle
                            ? FontWeight.w400
                            : FontWeight.w500,
                        letterSpacing: referenceStyle ? 0 : null,
                      ),
                    ),
                    if (subtitle != null && subtitle!.isNotEmpty) ...[
                      const SizedBox(height: 1),
                      Text(
                        subtitle!,
                        style: TextStyle(
                          color: colors.textMuted,
                          fontSize: 11,
                          height: 1.5,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
              if (trailing != null) ...[
                const SizedBox(width: 10),
                trailing!,
              ] else if (onTap != null)
                IconTheme(
                  data: IconThemeData(color: colors.textMuted),
                  child: referenceStyle
                      ? const WebIcon.chevronRight(size: 14)
                      : const Icon(Icons.chevron_right, size: 16),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Keeps the phone's 44px touch target with the mock's compact switch track.
class PhoneSettingsSwitch extends StatelessWidget {
  const PhoneSettingsSwitch({
    super.key,
    required this.value,
    required this.onChanged,
  });

  final bool value;
  final ValueChanged<bool>? onChanged;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return SizedBox(
      width: 44,
      height: 44,
      child: Transform.scale(
        scale: .65,
        transformHitTests: false,
        child: Switch(
          value: value,
          onChanged: onChanged,
          trackOutlineColor: const WidgetStatePropertyAll(Colors.transparent),
          trackColor: WidgetStateProperty.resolveWith(
            (states) => states.contains(WidgetState.selected)
                ? colors.textPrimary
                : colors.border,
          ),
          thumbColor: WidgetStateProperty.resolveWith(
            (states) => states.contains(WidgetState.selected)
                ? colors.canvas
                : colors.textMuted,
          ),
        ),
      ),
    );
  }
}

class PhoneSettingsEmpty extends StatelessWidget {
  const PhoneSettingsEmpty(this.text, {super.key});

  final String text;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 28),
    child: Text(
      text,
      textAlign: TextAlign.center,
      style: TextStyle(color: KantoColors.of(context).textMuted, fontSize: 13),
    ),
  );
}
