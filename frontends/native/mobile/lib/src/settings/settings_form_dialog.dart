import 'package:flutter/material.dart';

import '../color_tokens.dart';
import 'phone_preferences.dart';

/// Phone settings sheet. A failed save keeps the form and its draft open.
class SettingsFormDialog extends StatefulWidget {
  const SettingsFormDialog({
    super.key,
    required this.title,
    required this.fields,
    required this.controllers,
    this.onSave,
    this.onFailure,
    this.onRemove,
    this.onRevoke,
    this.removeMessage,
    this.subtitle,
    this.saveLabel = 'Save',
    this.failureMessage,
  });

  final String title;
  final String? subtitle;
  final List<Widget> fields;
  final List<TextEditingController> controllers;
  final Future<void> Function()? onSave;

  /// Handles an unconfirmed action that must not be submitted again.
  final VoidCallback? onFailure;
  final Future<void> Function()? onRemove;
  final Future<void> Function()? onRevoke;
  final String? removeMessage;
  final String saveLabel;
  final String? failureMessage;

  @override
  State<SettingsFormDialog> createState() => _SettingsFormDialogState();
}

class _SettingsFormDialogState extends State<SettingsFormDialog> {
  final _form = GlobalKey<FormState>();
  final _feedback = PhoneSettingsFeedback();
  bool _busy = false, _unconfirmed = false;

  @override
  void dispose() {
    _feedback.clear();
    for (final controller in widget.controllers) {
      controller.dispose();
    }
    super.dispose();
  }

  Future<void> _submit(
    Future<void> Function() action, {
    bool validate = true,
  }) async {
    if (_busy) return;
    final finish = _feedback.begin(context, aboveSheet: true);
    if (validate && !(_form.currentState?.validate() ?? false)) return;
    setState(() => _busy = true);
    try {
      await action();
      if (!mounted) return;
      setState(() => _busy = false);
      // Let PopScope allow the acknowledged save to close the sheet.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) {
          Navigator.of(context).pop(true);
        }
      });
    } catch (_) {
      if (!mounted) return;
      final onFailure = widget.onFailure;
      setState(() {
        _busy = false;
        _unconfirmed = onFailure != null;
      });
      if (onFailure != null) {
        onFailure();
      } else {
        finish(widget.failureMessage ?? PhoneSettingsFeedback.saveFailure);
      }
    }
  }

  Future<void> _retire(bool revoke) async {
    if (_busy) return;
    _feedback.clear();
    if (widget.removeMessage != null) {
      final confirmed = await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: Text(revoke ? 'Revoke secret?' : 'Delete secret?'),
          content: Text(widget.removeMessage!),
          actions: [
            OutlinedButton(
              onPressed: () => Navigator.of(context).pop(false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () => Navigator.of(context).pop(true),
              child: Text(revoke ? 'Revoke' : 'Delete'),
            ),
          ],
        ),
      );
      if (confirmed != true || !mounted) return;
    }
    await _submit(
      revoke ? widget.onRevoke! : widget.onRemove!,
      validate: false,
    );
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final media = MediaQuery.of(context);
    final border = OutlineInputBorder(
      borderRadius: BorderRadius.circular(8),
      borderSide: BorderSide(color: colors.border),
    );
    return PopScope(
      canPop: !_busy,
      child: Padding(
        padding: EdgeInsets.only(bottom: media.viewInsets.bottom),
        child: ConstrainedBox(
          constraints: BoxConstraints(
            maxHeight:
                (media.size.height -
                    media.viewInsets.bottom -
                    media.padding.top) *
                .92,
          ),
          child: Material(
            color: colors.panel,
            shape: RoundedRectangleBorder(
              side: BorderSide(color: colors.border),
              borderRadius: const BorderRadius.vertical(
                top: Radius.circular(16),
              ),
            ),
            clipBehavior: Clip.antiAlias,
            child: Theme(
              data: Theme.of(context).copyWith(
                inputDecorationTheme: InputDecorationTheme(
                  isDense: true,
                  filled: false,
                  floatingLabelBehavior: FloatingLabelBehavior.always,
                  labelStyle: TextStyle(fontSize: 12, color: colors.textMuted),
                  hintStyle: TextStyle(fontSize: 14, color: colors.textMuted),
                  contentPadding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 14,
                  ),
                  border: border,
                  enabledBorder: border,
                ),
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Padding(
                    padding: const EdgeInsets.fromLTRB(18, 14, 14, 10),
                    child: Row(
                      children: [
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                widget.title,
                                style: TextStyle(
                                  color: colors.textPrimary,
                                  fontSize: 15,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                              if (widget.subtitle != null)
                                Text(
                                  widget.subtitle!,
                                  style: TextStyle(
                                    color: colors.textMuted,
                                    fontSize: 12,
                                  ),
                                ),
                            ],
                          ),
                        ),
                        IconButton(
                          tooltip: 'Close',
                          onPressed: _busy
                              ? null
                              : () => Navigator.of(context).pop(),
                          icon: Icon(
                            Icons.close,
                            size: 16,
                            color: colors.textMuted,
                          ),
                        ),
                      ],
                    ),
                  ),
                  Flexible(
                    child: SingleChildScrollView(
                      padding: const EdgeInsets.all(12),
                      child: Form(
                        key: _form,
                        onChanged: _feedback.clear,
                        child: AbsorbPointer(
                          absorbing: _busy,
                          child: Column(
                            mainAxisSize: MainAxisSize.min,
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              for (
                                var index = 0;
                                index < widget.fields.length;
                                index++
                              ) ...[
                                if (index > 0) const SizedBox(height: 16),
                                widget.fields[index],
                              ],
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                  if (widget.onSave != null ||
                      widget.onRemove != null ||
                      widget.onRevoke != null)
                    Container(
                      padding: EdgeInsets.fromLTRB(
                        12,
                        10,
                        12,
                        10 + media.padding.bottom,
                      ),
                      decoration: BoxDecoration(
                        border: Border(top: BorderSide(color: colors.border)),
                      ),
                      child: Wrap(
                        alignment: WrapAlignment.end,
                        spacing: 8,
                        runSpacing: 8,
                        children: [
                          if (widget.onRemove != null)
                            TextButton(
                              onPressed: _busy ? null : () => _retire(false),
                              style: TextButton.styleFrom(
                                foregroundColor: colors.danger,
                              ),
                              child: Text(
                                widget.removeMessage == null
                                    ? 'Remove'
                                    : 'Delete',
                              ),
                            ),
                          if (widget.onRevoke != null)
                            TextButton(
                              onPressed: _busy ? null : () => _retire(true),
                              child: const Text('Revoke'),
                            ),
                          OutlinedButton(
                            onPressed: _busy
                                ? null
                                : () => Navigator.of(context).pop(),
                            child: const Text('Cancel'),
                          ),
                          if (widget.onSave != null)
                            FilledButton(
                              onPressed: _busy || _unconfirmed
                                  ? null
                                  : () => _submit(widget.onSave!),
                              child: Text(_busy ? 'Saving…' : widget.saveLabel),
                            ),
                        ],
                      ),
                    ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
