import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../bridge.dart';
import '../composer/choice_page.dart' show ComposerActionToast;
import '../rust/api.dart' as api;

/// Download to a private temporary file, then let Android own playback and audio.
/// Closing the loading view cancels the download after the current chunk.
class VideoPreview extends StatefulWidget {
  const VideoPreview({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.chatId,
    required this.file,
  });

  final KantoBridge bridge;
  final String machineId;
  final int chatId;
  final api.AttachmentInfo file;

  @override
  State<VideoPreview> createState() => _VideoPreviewState();
}

class _VideoPreviewState extends State<VideoPreview> {
  static const _channel = MethodChannel('bot.kanto.flutter/media');
  final _toast = ComposerActionToast();
  bool _failed = false;
  double _progress = 0;
  bool _playing = false;

  @override
  void initState() {
    super.initState();
    unawaited(_play());
  }

  Future<void> _play() async {
    _toast.clear();
    setState(() {
      _failed = false;
      _progress = 0;
    });
    Directory? directory;
    RandomAccessFile? output;
    try {
      final cache = await _channel.invokeMethod<String>('cacheDir');
      if (!mounted) return;
      if (cache == null) throw StateError('Video cache unavailable');
      directory = await Directory(cache).createTemp('video-');
      final file = File('${directory.path}/video');
      output = await file.open(mode: FileMode.write);
      var offset = BigInt.zero;
      while (mounted && offset < widget.file.size) {
        final chunk = await widget.bridge.attachmentChunk(
          widget.machineId,
          widget.chatId,
          widget.file.id,
          offset,
        );
        if (!mounted) return;
        if (chunk.total != widget.file.size ||
            chunk.bytes.isEmpty ||
            offset + BigInt.from(chunk.bytes.length) > chunk.total) {
          throw StateError('The attachment download was incomplete.');
        }
        await output.writeFrom(chunk.bytes);
        offset += BigInt.from(chunk.bytes.length);
        if (mounted) {
          setState(
            () => _progress = offset.toDouble() / widget.file.size.toDouble(),
          );
        }
      }
      await output.close();
      output = null;
      if (!mounted || ModalRoute.of(context)?.isCurrent != true) return;
      _playing = true;
      await _channel.invokeMethod<void>('playVideo', {
        'path': file.path,
        'name': widget.file.name,
      });
      _playing = false;
      if (mounted && ModalRoute.of(context)?.isCurrent == true) {
        Navigator.pop(context);
      }
    } catch (_) {
      _playing = false;
      if (mounted && ModalRoute.of(context)?.isCurrent == true) {
        setState(() => _failed = true);
        _toast.show(context, "Couldn't play the video. Try again.");
      }
    } finally {
      try {
        await output?.close();
      } on FileSystemException {
        // Cleanup does not change the playback result.
      }
      try {
        await directory?.delete(recursive: true);
      } on FileSystemException {
        // The temporary directory may already be gone.
      }
    }
  }

  @override
  void dispose() {
    _toast.clear();
    if (_playing) {
      unawaited(
        _channel.invokeMethod<void>('closeVideo').catchError((Object _) {}),
      );
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: Text(widget.file.name)),
    body: Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: _failed
            ? TextButton(
                onPressed: () {
                  if (_failed) unawaited(_play());
                },
                child: const Text('Retry'),
              )
            : CircularProgressIndicator(value: _progress),
      ),
    ),
  );
}
