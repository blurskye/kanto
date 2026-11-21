import 'package:flutter/material.dart';

import '../color_tokens.dart';
import 'phone_settings_detail.dart';
import 'focus_settings_dialog.dart';
import 'phone_preferences.dart';
import 'notification_delivery.dart';

class NotificationsPage extends StatefulWidget {
  const NotificationsPage({super.key});

  @override
  State<NotificationsPage> createState() => _NotificationsPageState();
}

class _NotificationsPageState extends State<NotificationsPage> {
  bool _more = false;
  final _feedback = PhoneSettingsFeedback();

  Future<void> _allow(NotificationDelivery delivery, String permission) async {
    final finish = _feedback.begin(context);
    final opened = permission == 'denied'
        ? await delivery.requestPermission()
        : await delivery.openSettings();
    finish(opened ? null : "Couldn't open notification settings. Try again.");
  }

  String _kind(String label) => switch (label) {
    'Mute notifications at set times' => 'quiet',
    'Sound' => 'sound',
    _ => notificationLabels.entries.firstWhere((e) => e.value == label).key,
  };

  Widget _switch(String label) {
    final colors = KantoColors.of(context);
    final preferences = PhonePreferencesScope.maybeOf(context);
    final saved = preferences?.value;
    final value = saved?.notifications ?? defaultNotifications;
    final kind = _kind(label);
    final checked = notificationEnabled(value, kind);
    final enabled =
        NotificationDeliveryScope.maybeOf(context)?.permission == 'granted' &&
        saved != null;
    void toggle() => _feedback.save(
      context,
      preferences!,
      saved!.copyWith(notifications: changeNotification(value, kind, !checked)),
    );
    return Semantics(
      label: label,
      toggled: checked,
      enabled: enabled,
      child: InkWell(
        onTap: enabled ? toggle : null,
        child: SizedBox(
          height: 62,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 11),
            child: Row(
              children: [
                Expanded(
                  child: Text(label, style: const TextStyle(fontSize: 13)),
                ),
                SizedBox(
                  width: 44,
                  height: 44,
                  child: Center(
                    child: Opacity(
                      opacity: enabled ? 1 : .5,
                      child: Container(
                        width: 34,
                        height: 20,
                        padding: const EdgeInsets.all(3),
                        alignment: checked
                            ? Alignment.centerRight
                            : Alignment.centerLeft,
                        decoration: BoxDecoration(
                          color: checked ? colors.textPrimary : colors.border,
                          borderRadius: BorderRadius.circular(20),
                        ),
                        child: Container(
                          width: 14,
                          height: 14,
                          decoration: BoxDecoration(
                            color: checked
                                ? focusSettingsBackground(context)
                                : colors.textMuted,
                            shape: BoxShape.circle,
                          ),
                        ),
                      ),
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

  Widget _group(List<String> labels) {
    final colors = KantoColors.of(context);
    return Container(
      decoration: BoxDecoration(
        color: colors.panel,
        border: Border.all(color: colors.border),
        borderRadius: BorderRadius.circular(13),
      ),
      padding: EdgeInsets.symmetric(horizontal: labels.length > 1 ? 12 : 0),
      child: Column(
        children: [
          for (var index = 0; index < labels.length; index++)
            Stack(
              children: [
                _switch(labels[index]),
                if (index > 0)
                  Positioned(
                    top: 0,
                    left: 12,
                    right: 12,
                    child: Divider(
                      height: 1,
                      thickness: 1,
                      color: colors.border,
                    ),
                  ),
              ],
            ),
        ],
      ),
    );
  }

  Widget _section(String title, Widget child, {double bottom = 20}) => Padding(
    padding: EdgeInsets.only(bottom: bottom),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(9, 6, 0, 13),
          child: Text(
            title,
            style: TextStyle(
              fontSize: 11,
              height: 1.2,
              fontWeight: FontWeight.w500,
              color: KantoColors.of(context).textMuted,
            ),
          ),
        ),
        child,
      ],
    ),
  );

  String _time(int minute) =>
      '${(minute ~/ 60).toString().padLeft(2, '0')}:${(minute % 60).toString().padLeft(2, '0')}';

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final delivery = NotificationDeliveryScope.maybeOf(context);
    final preferences = PhonePreferencesScope.maybeOf(context);
    final quiet = preferences?.value?.notifications;
    final permission = delivery?.permission ?? 'unavailable';
    return PhoneSettingsDetail(
      title: 'Notifications',
      surfaceColor: focusSettingsBackground(context),
      topPadding: 14,
      children: [
        if (permission == 'denied' || permission == 'settings')
          PhoneSettingsCard(
            children: [
              PhoneSettingsTile(
                title: 'Allow notifications',
                trailing: TextButton(
                  onPressed: () => _allow(delivery!, permission),
                  child: Text(
                    permission == 'denied' ? 'Allow' : 'Open settings',
                  ),
                ),
              ),
            ],
          ),
        _section(
          'Notify me about',
          _group([
            for (final kind in const [
              'completion',
              'question',
              'bot_ask',
              'failure',
              'low_quota',
            ])
              notificationLabels[kind]!,
          ]),
        ),
        _section(
          'Quiet hours',
          Column(
            children: [
              _group(const ['Mute notifications at set times']),
              if (quiet?.quietStart != null) ...[
                Row(
                  children: [
                    for (final start in [true, false])
                      Expanded(
                        child: TextButton(
                          onPressed: () async {
                            final minute =
                                (start ? quiet?.quietStart : quiet?.quietEnd) ??
                                1320;
                            _feedback.begin(context);
                            final selected = await showTimePicker(
                              context: context,
                              initialTime: TimeOfDay(
                                hour: minute ~/ 60,
                                minute: minute % 60,
                              ),
                            );
                            if (selected == null || !context.mounted) return;
                            final current = preferences!.value!;
                            final saved = current.notifications!;
                            final next = selected.hour * 60 + selected.minute;
                            if (next ==
                                (start ? saved.quietEnd : saved.quietStart)) {
                              return;
                            }
                            await _feedback.save(
                              context,
                              preferences,
                              current.copyWith(
                                notifications: changeNotification(
                                  saved,
                                  'quiet',
                                  true,
                                  start: start ? next : saved.quietStart,
                                  end: start ? saved.quietEnd : next,
                                ),
                              ),
                            );
                          },
                          child: Text(
                            '${start ? 'Start' : 'End'} ${_time((start ? quiet?.quietStart : quiet?.quietEnd) ?? 1320)}',
                          ),
                        ),
                      ),
                  ],
                ),
              ],
            ],
          ),
          bottom: 26,
        ),
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton(
            style: TextButton.styleFrom(
              foregroundColor: colors.textMuted,
              padding: const EdgeInsets.symmetric(horizontal: 8),
              textStyle: const TextStyle(
                fontFamily: 'Phone Sans',
                fontSize: 12,
              ),
            ),
            onPressed: () => setState(() => _more = !_more),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(
                  _more ? Icons.arrow_drop_down : Icons.arrow_right,
                  size: 16,
                ),
                const SizedBox(width: 0),
                const Text('More notifications'),
              ],
            ),
          ),
        ),
        if (_more) ...[
          _group(const [
            'Scheduled prompt results',
            'Expiring reset benefits',
            'Sound',
          ]),
          const SizedBox(height: 12),
        ],
      ],
    );
  }
}
