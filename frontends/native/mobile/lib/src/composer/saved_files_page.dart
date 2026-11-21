import 'dart:async';

import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../rust/api.dart' as api;

/// The files saved for this chat, read-only, as the web's Saved files gallery lists them. Attaching
/// and deleting stay on the computer's gallery for now.
class SavedFilesPage extends StatefulWidget {
  const SavedFilesPage({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.directoryId,
    required this.onBack,
  });

  final KantoBridge bridge;
  final String machineId;
  final String? directoryId;

  /// Returns to the sheet's main page.
  final VoidCallback onBack;

  @override
  State<SavedFilesPage> createState() => _SavedFilesPageState();
}

class _SavedFilesPageState extends State<SavedFilesPage> {
  List<api.SavedFileRow>? _files;
  Timer? _retry;
  int _resource = 0;
  StreamSubscription<api.MachineUpdate>? _watch;
  int _request = 0;

  @override
  void initState() {
    super.initState();
    _start();
  }

  @override
  void didUpdateWidget(SavedFilesPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge == widget.bridge &&
        oldWidget.machineId == widget.machineId &&
        oldWidget.directoryId == widget.directoryId) {
      return;
    }
    _resource++;
    _retry?.cancel();
    unawaited(_watch?.cancel());
    _files = null;
    _start();
  }

  void _start() {
    unawaited(_load());
    if (widget.directoryId != null) {
      final machineId = widget.machineId;
      _watch = widget.bridge.watchMachine(machineId).listen((update) {
        if (update is api.MachineUpdate_RunSettled ||
            (update is api.MachineUpdate_DataChanged &&
                update.machineId == machineId &&
                update.domain == api.PhoneChangeDomain.all)) {
          unawaited(_load());
        }
      }, onError: (Object _) {});
    }
  }

  @override
  void dispose() {
    _retry?.cancel();
    unawaited(_watch?.cancel());
    super.dispose();
  }

  Future<void> _load({int delay = 500}) async {
    final resource = _resource;
    _retry?.cancel();
    final request = ++_request;
    bool current() => mounted && resource == _resource && request == _request;
    late final List<api.SavedFileRow> files;
    try {
      files = await _loadFiles();
    } catch (_) {
      if (current()) {
        _retry = Timer(Duration(milliseconds: delay), () {
          if (current()) {
            unawaited(_load(delay: delay < 8000 ? delay * 2 : delay));
          }
        });
      }
      return;
    }
    if (current()) setState(() => _files = files);
  }

  Future<List<api.SavedFileRow>> _loadFiles() async {
    final bridge = widget.bridge;
    final machineId = widget.machineId;
    final directoryId = widget.directoryId ?? '';
    final files = <api.SavedFileRow>[];
    String? after;
    do {
      final page = await bridge.savedFiles(machineId, directoryId, after);
      files.addAll(page.rows);
      after = page.nextAfter;
    } while (mounted && after != null);
    return files;
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final files = _files;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton(
            key: const ValueKey('saved-back'),
            onPressed: widget.onBack,
            style: TextButton.styleFrom(
              foregroundColor: colors.textMuted,
              padding: const EdgeInsets.symmetric(horizontal: 8),
            ),
            child: const Text(
              '‹ Back',
              style: TextStyle(fontSize: 13.6, fontWeight: FontWeight.w400),
            ),
          ),
        ),
        if (files != null && files.isEmpty)
          Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              children: [
                Text(
                  'No saved files here',
                  style: TextStyle(color: colors.textMuted, fontSize: 13.6),
                ),
                const SizedBox(height: 6),
                Text(
                  'Files you create or attach here are saved with this chat.',
                  textAlign: TextAlign.center,
                  style: TextStyle(color: colors.textMuted, fontSize: 12.8),
                ),
              ],
            ),
          )
        else if (files != null)
          Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final file in files)
                Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 8,
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        file.file.name,
                        style: TextStyle(
                          color: colors.textPrimary,
                          fontSize: 14.4,
                        ),
                      ),
                      Text(
                        '${file.kind} · ${file.sizeLabel}',
                        style: TextStyle(color: colors.textMuted, fontSize: 12),
                      ),
                    ],
                  ),
                ),
            ],
          ),
      ],
    );
  }
}
