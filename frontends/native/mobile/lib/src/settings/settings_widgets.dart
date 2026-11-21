import 'package:flutter/material.dart';

import 'phone_settings_detail.dart' show PhoneSettingsSwitch;

import '../color_tokens.dart';
import 'phone_settings_shell.dart';

/// A settings row with a label and a chevron, for a row that opens another page.
class SettingsRow extends StatelessWidget {
  const SettingsRow({
    super.key,
    required this.label,
    required this.onTap,
    this.icon,
    this.iconWidget,
    this.compact = false,
  });

  final String label;
  final VoidCallback onTap;

  /// The row's icon, shown before the label.
  final IconData? icon;
  final Widget? iconWidget;
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(12),
      child: SizedBox(
        height: compact ? 44 : 62,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 11),
          child: Row(
            children: [
              if (icon != null || iconWidget != null) ...[
                Container(
                  width: compact ? 26 : 27,
                  height: compact ? 26 : 27,
                  decoration: BoxDecoration(
                    color: colors.raised,
                    borderRadius: BorderRadius.circular(7),
                  ),
                  child: IconTheme(
                    data: IconThemeData(color: colors.textSecondary, size: 16),
                    child: Center(child: iconWidget ?? Icon(icon)),
                  ),
                ),
                SizedBox(width: compact ? 9 : 10),
              ],
              Expanded(
                child: Text(
                  label,
                  style: TextStyle(
                    color: colors.textPrimary,
                    fontSize: 13,
                    letterSpacing: iconWidget != null ? 0 : null,
                  ),
                ),
              ),
              Icon(
                Icons.chevron_right_rounded,
                color: colors.textMuted,
                size: compact ? 14 : 16,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// A label over its value, the way the web's settings show a fact.
class SettingsFact extends StatelessWidget {
  const SettingsFact({super.key, required this.label, required this.value});

  final String label;
  final String value;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            label,
            style: TextStyle(
              color: colors.textPrimary,
              fontSize: 14.4,
              fontWeight: FontWeight.w600,
            ),
          ),
          const SizedBox(height: 2),
          Text(
            value,
            style: TextStyle(color: colors.textSecondary, fontSize: 14.4),
          ),
        ],
      ),
    );
  }
}

/// A short help line under a setting.
class SettingsNote extends StatelessWidget {
  const SettingsNote(this.text, {super.key, this.isError = false});

  final String text;
  final bool isError;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 4, 12, 8),
      child: Text(
        text,
        style: TextStyle(
          color: isError ? colors.danger : colors.textMuted,
          fontSize: 13,
          height: 1.4,
        ),
      ),
    );
  }
}

/// A title with a switch, and an optional note under the title.
class SettingsSwitchRow extends StatelessWidget {
  const SettingsSwitchRow({
    super.key,
    required this.title,
    required this.value,
    required this.onChanged,
    this.note,
  });

  final String title;
  final String? note;
  final bool value;

  /// Null while the value cannot be changed yet.
  final ValueChanged<bool>? onChanged;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final text = note;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 9),
      child: ConstrainedBox(
        constraints: const BoxConstraints(minHeight: 44),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    title,
                    style: TextStyle(color: colors.textPrimary, fontSize: 13),
                  ),
                  if (text != null) ...[
                    const SizedBox(height: 2),
                    Text(
                      text,
                      style: TextStyle(
                        color: colors.textMuted,
                        fontSize: 11,
                        height: 1.4,
                      ),
                    ),
                  ],
                ],
              ),
            ),
            const SizedBox(width: 12),
            PhoneSettingsSwitch(value: value, onChanged: onChanged),
          ],
        ),
      ),
    );
  }
}

/// The title of a group of rows on a settings page.
class SettingsSectionTitle extends StatelessWidget {
  const SettingsSectionTitle(this.title, {super.key});

  final String title;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(9, 6, 0, 10),
      child: Text(
        title,
        style: TextStyle(
          color: colors.textMuted,
          fontSize: 11,
          fontWeight: FontWeight.w500,
        ),
      ),
    );
  }
}

/// A setting this phone does not offer, with the reason it is not offered.
class SettingsSupportRow extends StatelessWidget {
  const SettingsSupportRow({
    super.key,
    required this.label,
    required this.reason,
  });

  final String label;
  final String reason;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  label,
                  style: TextStyle(
                    color: colors.textPrimary,
                    fontSize: 14.4,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              Text(
                'Unavailable',
                style: TextStyle(color: colors.textMuted, fontSize: 13),
              ),
            ],
          ),
          const SizedBox(height: 2),
          Text(
            reason,
            style: TextStyle(
              color: colors.textMuted,
              fontSize: 13,
              height: 1.4,
            ),
          ),
        ],
      ),
    );
  }
}

/// A read-only row: a title, a detail line under it, and an optional value at the end.
class SettingsInfoRow extends StatelessWidget {
  const SettingsInfoRow({
    super.key,
    required this.title,
    required this.detail,
    this.trailing,
  });

  final String title;
  final String detail;
  final String? trailing;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final end = trailing;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  style: TextStyle(color: colors.textPrimary, fontSize: 15.2),
                ),
                const SizedBox(height: 2),
                Text(
                  detail,
                  style: TextStyle(
                    color: colors.textMuted,
                    fontSize: 13,
                    height: 1.4,
                  ),
                ),
              ],
            ),
          ),
          if (end != null) ...[
            const SizedBox(width: 12),
            Text(
              end,
              style: TextStyle(color: colors.textSecondary, fontSize: 13),
            ),
          ],
        ],
      ),
    );
  }
}

/// A settings page whose content is built in a later pass.
class SettingsPage extends StatelessWidget {
  const SettingsPage({super.key, required this.title});

  final String title;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Scaffold(
      backgroundColor: colors.canvas,
      appBar: AppBar(
        backgroundColor: colors.canvas,
        foregroundColor: colors.textPrimary,
        elevation: 0,
        title: Text(title),
      ),
      body: Center(
        child: Text(
          'Not built yet',
          style: TextStyle(color: colors.textMuted, fontSize: 15.2),
        ),
      ),
    );
  }
}

/// A settings page for something the phone does not offer, and why.
class SettingsUnsupportedPage extends StatelessWidget {
  const SettingsUnsupportedPage({
    super.key,
    required this.title,
    required this.reason,
  });

  final String title;
  final String reason;

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return Scaffold(
      backgroundColor: colors.canvas,
      appBar: PhoneSettingsHeader(title: title),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.fromLTRB(12, 14, 12, 24),
          children: [
            PhoneSettingsCard(children: [SettingsNote(reason)]),
          ],
        ),
      ),
    );
  }
}
