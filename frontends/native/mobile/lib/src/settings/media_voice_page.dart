import 'package:flutter/material.dart';

import 'phone_settings_dropdown.dart';

import '../bridge.dart';
import 'focus_settings_dialog.dart' show focusSettingsBackground;
import '../rust/api.dart' as api;
import 'phone_settings_shell.dart';
import 'settings_icon.dart';
import 'phone_preferences.dart';
import 'phone_settings_detail.dart'
    show PhoneSettingsDetail, PhoneSettingsMachinePicker, SettingsRead;
import 'settings_widgets.dart';

class MediaVoicePage extends StatefulWidget {
  const MediaVoicePage({
    super.key,
    required this.bridge,
    required this.machineId,
  });
  final KantoBridge bridge;
  final String? machineId;

  @override
  State<MediaVoicePage> createState() => _MediaVoicePageState();
}

class _MediaVoicePageState extends State<MediaVoicePage> {
  late String? _machineId = widget.machineId;
  api.MediaPreferences? _saved;
  final _selections = <String>[];
  bool _upload = false, _microphone = false, _autoplay = false, _saving = false;
  final _limit = TextEditingController();
  final _preferences = SettingsRead<api.MediaPreferences>();
  final _feedback = PhoneSettingsFeedback();
  Object? _read;
  bool _awaitingRevision = false;
  String? _limitError;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(MediaVoicePage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _select(widget.machineId);
    }
  }

  @override
  void dispose() {
    _preferences.cancel();
    _feedback.clear();
    _limit.dispose();
    super.dispose();
  }

  void _select(String? id) {
    _read = null;
    _preferences.cancel(clear: true);
    _feedback.clear();
    setState(() {
      _machineId = id;
      _saved = null;
      _saving = false;
      _awaitingRevision = false;
      _limitError = null;
    });
    _load();
  }

  Future<void> _load() async {
    final id = _machineId;
    if (id == null || _saving) return;
    final bridge = widget.bridge;
    final read = _read = Object();
    await _preferences.load(() async {
      final value = await bridge.loadMediaPreferences(id);
      if (value.partial && mounted && read == _read) {
        // Keep choices from the last good read while missing choices recover.
        final choices = {
          for (final choice in _saved?.choices ?? <api.MediaModelChoice>[])
            (choice.kind, choice.value): choice,
          for (final choice in value.choices)
            (choice.kind, choice.value): choice,
        };
        _accept(
          api.MediaPreferences(
            revision: value.revision,
            selections: value.selections,
            choices: choices.values.toList(),
            partial: true,
            allowProviderUpload: value.allowProviderUpload,
            allowMicrophone: value.allowMicrophone,
            autoplaySpeech: value.autoplaySpeech,
            captureLimitSeconds: value.captureLimitSeconds,
          ),
        );
        throw StateError('Incomplete media choices');
      }
      return value;
    }, () => _accept(_preferences.value!));
  }

  void _accept(api.MediaPreferences value) {
    final keepDraft = _dirty;
    setState(() {
      _saved = value;
      _awaitingRevision = false;
      if (!keepDraft) _restore(value);
    });
  }

  void _restore(api.MediaPreferences value) {
    _selections
      ..clear()
      ..addAll(value.selections);
    _upload = value.allowProviderUpload;
    _microphone = value.allowMicrophone;
    _autoplay = value.autoplaySpeech;
    _limit.text = '${value.captureLimitSeconds}';
  }

  void _edit(VoidCallback change) {
    _feedback.clear();
    setState(change);
  }

  void _discard() {
    _edit(() {
      _limitError = null;
      _restore(_saved!);
    });
    _load();
  }

  bool get _dirty {
    final saved = _saved;
    return saved != null &&
        (List.generate(
              5,
              (i) => _selections[i] != saved.selections[i],
            ).any((v) => v) ||
            _upload != saved.allowProviderUpload ||
            _microphone != saved.allowMicrophone ||
            _autoplay != saved.autoplaySpeech ||
            _limit.text != '${saved.captureLimitSeconds}');
  }

  Future<void> _save() async {
    final finish = _feedback.begin(context);
    final saved = _saved!;
    final limit = int.tryParse(_limit.text);
    if (limit == null || limit < 1 || limit > 300) {
      setState(
        () =>
            _limitError = 'Recording limit must be between 1 and 300 seconds.',
      );
      return;
    }
    final id = _machineId!;
    final bridge = widget.bridge;
    final write = _read = Object();
    _preferences.cancel();
    final request = api.MediaPreferences(
      revision: saved.revision,
      selections: List.of(_selections),
      choices: saved.choices,
      partial: saved.partial,
      allowProviderUpload: _upload,
      allowMicrophone: _microphone,
      autoplaySpeech: _autoplay,
      captureLimitSeconds: limit,
    );
    setState(() {
      _saving = true;
      _limitError = null;
    });
    try {
      await bridge.saveMediaPreferences(id, request);
    } catch (_) {
      if (!mounted || _read != write) return;
      setState(() => _saving = false);
      finish("Couldn't save the media settings. Try again.");
      _load();
      return;
    }
    if (!mounted || _read != write) return;
    setState(() {
      _saved = request;
      _restore(request);
      _saving = false;
      _awaitingRevision = true;
    });
    _load();
  }

  @override
  Widget build(BuildContext context) {
    final saved = _saved;
    return PhoneSettingsDetail(
      referenceStyle: true,
      title: 'Media & voice',
      surfaceColor: focusSettingsBackground(context),
      onRefresh: _load,
      machinePicker: PhoneSettingsMachinePicker(
        referenceStyle: true,
        bridge: widget.bridge,
        value: _machineId,
        onChanged: _dirty || _saving ? null : _select,
      ),
      children: [
        if (_machineId == null) const SettingsNote('No machine is chosen.'),
        if (saved != null) ...[
          PhoneSettingsSection(
            referenceStyle: true,
            title: 'Models',
            child: PhoneSettingsCard(
              children: [
                for (final (i, label, icon) in const [
                  (0, 'Image generation', 'Media & voice'),
                  (1, 'Video generation', 'play'),
                  (2, 'Transcription', 'file'),
                  (3, 'Speech', 'send'),
                  (4, 'Realtime voice', 'mic'),
                ])
                  Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 11,
                      vertical: 9,
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Row(
                          children: [
                            Container(
                              width: 27,
                              height: 27,
                              decoration: BoxDecoration(
                                color: Theme.of(
                                  context,
                                ).colorScheme.surfaceContainerHigh,
                                borderRadius: BorderRadius.circular(7),
                              ),
                              child: Center(child: SettingsIcon(icon)),
                            ),
                            const SizedBox(width: 10),
                            Text(
                              label,
                              style: const TextStyle(
                                fontSize: 13,
                                fontWeight: FontWeight.w500,
                                letterSpacing: 0,
                              ),
                            ),
                          ],
                        ),
                        const SizedBox(height: 8),
                        PhoneSettingsDropdown<String>(
                          title: label,
                          searchable: true,
                          initialValue: _selections[i],
                          key: ValueKey('$i-${_selections[i]}'),
                          decoration: const InputDecoration(
                            isDense: true,
                            border: OutlineInputBorder(),
                          ),
                          items: [
                            const DropdownMenuItem(
                              value: '',
                              child: Text('Off'),
                            ),
                            if (_selections[i].isNotEmpty &&
                                !saved.choices.any(
                                  (c) =>
                                      c.kind == i && c.value == _selections[i],
                                ))
                              DropdownMenuItem(
                                value: _selections[i],
                                enabled: false,
                                child: const Text('Saved model'),
                              ),
                            for (final choice in {
                              for (final c in saved.choices.where(
                                (c) => c.kind == i,
                              ))
                                c.value: c,
                            }.values)
                              DropdownMenuItem(
                                value: choice.value,
                                enabled: choice.available,
                                child: Text(
                                  choice.label,
                                  overflow: TextOverflow.ellipsis,
                                ),
                              ),
                          ],
                          onChanged: _saving
                              ? null
                              : (v) => _edit(() => _selections[i] = v!),
                        ),
                      ],
                    ),
                  ),
              ],
            ),
          ),
          PhoneSettingsSection(
            referenceStyle: true,
            title: 'Privacy',
            child: PhoneSettingsCard(
              children: [
                SettingsSwitchRow(
                  title: 'Send media to the provider',
                  value: _upload,
                  onChanged: _saving ? null : (v) => _edit(() => _upload = v),
                ),
                SettingsSwitchRow(
                  title: 'Use the microphone',
                  value: _microphone,
                  onChanged: _saving
                      ? null
                      : (v) => _edit(() => _microphone = v),
                ),
                Padding(
                  padding: const EdgeInsets.all(12),
                  child: TextField(
                    controller: _limit,
                    enabled: !_saving,
                    keyboardType: TextInputType.number,
                    decoration: InputDecoration(
                      labelText: 'Recording limit (seconds)',
                      border: const OutlineInputBorder(),
                      errorText: _limitError,
                    ),
                    onChanged: (_) => _edit(() => _limitError = null),
                  ),
                ),
                SettingsSwitchRow(
                  title: 'Play speech automatically',
                  value: _autoplay,
                  onChanged: _saving ? null : (v) => _edit(() => _autoplay = v),
                ),
              ],
            ),
          ),
          if (_dirty) ...[
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                TextButton(
                  onPressed: _saving ? null : _discard,
                  child: const Text('Discard'),
                ),
                const SizedBox(width: 8),
                FilledButton(
                  onPressed: _saving || _awaitingRevision ? null : _save,
                  child: Text(_saving ? 'Saving…' : 'Save'),
                ),
              ],
            ),
            // Leave room for the page toast without covering the save buttons.
            const SizedBox(height: 40),
          ],
        ],
      ],
    );
  }
}
