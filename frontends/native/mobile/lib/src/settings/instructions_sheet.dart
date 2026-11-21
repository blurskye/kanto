import 'package:flutter/material.dart';

import '../color_tokens.dart';
import 'phone_settings_shell.dart';
import 'phone_preferences.dart';

/// Keeps the draft in the sheet when the backend refuses a save.
class InstructionsSheet extends StatefulWidget {
  const InstructionsSheet({
    super.key,
    required this.title,
    required this.text,
    required this.onSave,
  });

  final String title;
  final String text;
  final Future<void> Function(String) onSave;

  @override
  State<InstructionsSheet> createState() => _InstructionsSheetState();
}

class _InstructionsSheetState extends State<InstructionsSheet> {
  late final _text = TextEditingController(text: widget.text);
  bool _saving = false;
  final _feedback = PhoneSettingsFeedback();

  @override
  void dispose() {
    _feedback.clear();
    _text.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final finish = _feedback.begin(context, aboveSheet: true);
    setState(() => _saving = true);
    try {
      await widget.onSave(_text.text);
      if (mounted) Navigator.of(context).pop(true);
    } catch (_) {
      if (mounted) {
        setState(() => _saving = false);
        finish("Couldn't save. Try again.");
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    return PopScope(
      canPop: !_saving,
      child: Padding(
        padding: EdgeInsets.fromLTRB(
          12,
          12,
          12,
          12 + MediaQuery.viewInsetsOf(context).bottom,
        ),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(
                widget.title,
                style: TextStyle(
                  color: colors.textPrimary,
                  fontSize: 15,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(height: 16),
              TextField(
                controller: _text,
                enabled: !_saving,
                onChanged: (_) => _feedback.clear(),
                minLines: 8,
                maxLines: 12,
                decoration: const InputDecoration(
                  hintText: 'Tell every agent how you like to work',
                  border: OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: 12),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  TextButton(
                    onPressed: _saving
                        ? null
                        : () => Navigator.of(context).pop(),
                    child: const Text('Cancel'),
                  ),
                  const SizedBox(width: 8),
                  FilledButton(
                    onPressed: _saving ? null : _save,
                    child: Text(_saving ? 'Saving…' : 'Save'),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

Future<bool?> showInstructionsSheet(
  BuildContext context, {
  required String title,
  required String text,
  required Future<void> Function(String) onSave,
}) => showModalBottomSheet<bool>(
  context: context,
  isScrollControlled: true,
  useSafeArea: true,
  showDragHandle: true,
  backgroundColor: phoneSettingsBackground(context),
  builder: (_) => InstructionsSheet(title: title, text: text, onSave: onSave),
);
