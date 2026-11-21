import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../rust/api.dart' as api;
import 'general_profile_page.dart';
import 'phone_preferences.dart';
import 'phone_settings_detail.dart' show PhoneSettingsDetail;
import 'phone_settings_shell.dart';
import 'pools_models_page.dart';
import 'settings_widgets.dart';

/// Chat & input on this phone. The web page (features/settings/chat_input.rs) is
/// the spec, but the phone offers only the choices its composer and transcript use.
class ChatInputPage extends StatefulWidget {
  const ChatInputPage({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.onOpenConnectedMachines,
  });

  final KantoBridge bridge;
  final String? machineId;
  final VoidCallback onOpenConnectedMachines;

  @override
  State<ChatInputPage> createState() => _ChatInputPageState();
}

class _ChatInputPageState extends State<ChatInputPage> {
  final _feedback = PhoneSettingsFeedback();

  @override
  Widget build(BuildContext context) {
    final preferences = PhonePreferencesScope.of(context);
    final value = preferences.value;
    Future<void> save(api.DevicePreferences next) =>
        _feedback.save(context, preferences, next);
    return PhoneSettingsDetail(
      title: 'Chat & input',
      referenceStyle: true,
      children: [
        if (value != null)
          PhoneSettingsSection(
            title: 'Composer',
            child: PhoneSettingsCard(
              children: [
                Padding(
                  padding: const EdgeInsets.all(12),
                  child: Row(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: [
                      Flexible(
                        child: Text(
                          'Send with',
                          style: TextStyle(
                            fontSize: 13,
                            color: KantoColors.of(context).textPrimary,
                          ),
                        ),
                      ),
                      Flexible(
                        child: IntrinsicWidth(
                          child: PhoneSettingsChoices<api.PhoneSendShortcut>(
                            value: value.sendShortcut,
                            fontSize: 12,
                            referenceStyle: true,
                            segmentSpacing: 2,
                            options: const [
                              (api.PhoneSendShortcut.enter, 'Enter'),
                              (
                                api.PhoneSendShortcut.controlEnter,
                                'Ctrl+Enter',
                              ),
                            ],
                            onChanged: (choice) =>
                                save(value.copyWith(sendShortcut: choice)),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
                SettingsSwitchRow(
                  title: 'Copy buttons',
                  value: value.clipboardCopy,
                  onChanged: (on) => save(value.copyWith(clipboardCopy: on)),
                ),
              ],
            ),
          ),
        PhoneSettingsCard(
          children: [
            SettingsRow(
              label: 'Keys',
              compact: true,
              onTap: () => _open(
                context,
                GeneralProfilePage(
                  bridge: widget.bridge,
                  machineId: widget.machineId,
                  onOpenConnectedMachines: widget.onOpenConnectedMachines,
                ),
              ),
            ),
            SettingsRow(
              label: 'Defaults for new chats',
              compact: true,
              onTap: () => _open(
                context,
                PoolsModelsPage(
                  bridge: widget.bridge,
                  machineId: widget.machineId,
                ),
              ),
            ),
          ],
        ),
      ],
    );
  }

  void _open(BuildContext context, Widget page) {
    Navigator.of(context).push<void>(
      PhoneSettingsRoute<void>(
        builder: (_) => page,
        reducedMotion: phoneSettingsReducedMotion(context),
      ),
    );
  }
}
