import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../composer/choice_page.dart' show ComposerActionToast;
import '../icons.dart';
import '../phone_motion.dart';
import '../rust/api.dart' as api;
import '../workspace/tool_style.dart';
import '../workspace/audio_routes.dart';
import '../settings/phone_preferences.dart';

/// A recording belongs to this chat and never sends the composer.
class DictationButton extends StatefulWidget {
  const DictationButton({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.chatId,
    required this.text,
    required this.onChanged,
  });
  final KantoBridge bridge;
  final String machineId;
  final int chatId;
  final TextEditingController text;
  final ValueChanged<String> onChanged;

  @override
  State<DictationButton> createState() => _DictationButtonState();
}

class _DictationButtonState extends State<DictationButton>
    with WidgetsBindingObserver {
  static const _channel = MethodChannel('bot.kanto.flutter/dictation');
  final _toast = ComposerActionToast();
  late Future<api.MediaPreferences> _settings;
  bool _recording = false;
  bool _busy = false;
  Timer? _limit;
  Uint8List? _bytes;
  TextEditingValue? _edit;
  int _changes = 0;
  int _startedAt = 0;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    widget.text.addListener(_changed);
    _settings = widget.bridge.loadMediaPreferences(widget.machineId);
  }

  @override
  void didUpdateWidget(covariant DictationButton oldWidget) {
    super.didUpdateWidget(oldWidget);
    _settings = widget.bridge.loadMediaPreferences(widget.machineId);
  }

  void _changed() {
    _changes++;
    _toast.clear();
  }

  void _feedback(String message) {
    if (mounted && (ModalRoute.of(context)?.isCurrent ?? true)) {
      _toast.show(context, message);
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state != AppLifecycleState.resumed && _recording) _cancel();
    if (state == AppLifecycleState.resumed) {
      setState(() {
        _settings = widget.bridge.loadMediaPreferences(widget.machineId);
      });
    }
  }

  void _cancel() {
    _limit?.cancel();
    _recording = false;
    unawaited(_channel.invokeMethod<void>('cancel').catchError((Object _) {}));
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    _toast.clear();
    _limit?.cancel();
    unawaited(_channel.invokeMethod<void>('cancel').catchError((Object _) {}));
    widget.text.removeListener(_changed);
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  Future<void> _tap() async {
    if (_busy) return;
    _toast.clear();
    setState(() => _busy = true);
    try {
      if (_recording) {
        _limit?.cancel();
        _bytes = await _channel.invokeMethod<Uint8List>('stop');
        _recording = false;
      } else if (_bytes == null) {
        final settings = await widget.bridge.loadMediaPreferences(
          widget.machineId,
        );
        if (!mounted) return;
        if (!settings.allowMicrophone ||
            !settings.allowProviderUpload ||
            settings.selections[2].isEmpty) {
          _feedback('Set up dictation in Media & voice.');
          return;
        }
        _edit = widget.text.value;
        _startedAt = _changes;
        await const PhoneAudioRoutes(AudioDirection.input).acquire(
          PhonePreferencesScope.read(context)?.value?.audioInput,
        );
        if (!mounted) {
          await _channel.invokeMethod<void>('cancel');
          return;
        }
        _recording = true;
        _limit = Timer(Duration(seconds: settings.captureLimitSeconds), _tap);
        return;
      }
      final bytes = _bytes;
      if (bytes == null || bytes.isEmpty) {
        _bytes = null;
        _feedback('Record something first.');
        return;
      }
      final transcript = await widget.bridge.transcribeRecording(
        widget.machineId,
        widget.chatId,
        bytes,
      );
      _bytes = null;
      if (!mounted) return;
      final value = widget.text.value;
      if (_changes == _startedAt &&
          value == _edit &&
          (!value.composing.isValid || value.composing.isCollapsed)) {
        final selection = value.selection.isValid
            ? value.selection
            : TextSelection.collapsed(offset: value.text.length);
        final text = value.text.replaceRange(
          selection.start,
          selection.end,
          transcript,
        );
        widget.text.value = TextEditingValue(
          text: text,
          selection: TextSelection.collapsed(
            offset: selection.start + transcript.length,
          ),
        );
        widget.onChanged(text);
      } else {
        await showPhoneDialog<void>(
          context: context,
          builder: (dialog) => ToolDialog(
            title: const Text('Transcript'),
            content: SelectableText(transcript),
            actions: [
              ToolButton(
                onPressed: () =>
                    Clipboard.setData(ClipboardData(text: transcript)),
                child: const Text('Copy'),
              ),
              ToolButton(
                onPressed: () => Navigator.pop(dialog),
                child: const Text('Close'),
              ),
            ],
          ),
        );
      }
    } catch (_) {
      _recording = false;
      _limit?.cancel();
      _feedback("Couldn't transcribe. Try again.");
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) => FutureBuilder<api.MediaPreferences>(
    future: _settings,
    builder: (context, snapshot) {
      final settings = snapshot.data;
      if (settings == null ||
          !settings.allowMicrophone ||
          !settings.allowProviderUpload ||
          settings.selections[2].isEmpty) {
        return const SizedBox.shrink();
      }
      final colors = KantoColors.of(context);
      return Tooltip(
        message: _busy
            ? 'Transcribing…'
            : _recording
            ? 'Stop recording'
            : _bytes != null
            ? 'Retry transcription'
            : 'Dictate',
        child: ToolButton(
          onPressed: _busy ? null : _tap,
          style: TextButton.styleFrom(
            foregroundColor: _recording ? colors.danger : colors.textSecondary,
            padding: EdgeInsets.zero,
          ),
          child: _recording
              ? const WebIcon.stop(size: 16)
              : const WebIcon.mic(size: 16),
        ),
      );
    },
  );
}
