import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../bridge.dart';

/// A device-local list, separate for each machine and browser profile.
class BrowserRecents extends ChangeNotifier {
  BrowserRecents._(String machine, String profile)
    : _file = _open(machine, profile) {
    _ready = _load();
  }

  static const _limit = 6;
  static const _files = MethodChannel('bot.kanto.flutter/files');
  static final _stores = Expando<Map<(String, String), BrowserRecents>>();

  static BrowserRecents of(KantoBridge bridge, String machine, String profile) {
    final stores = _stores[bridge] ??= {};
    return stores.putIfAbsent(
      (machine, profile),
      () => BrowserRecents._(machine, profile),
    );
  }

  final Future<File?> _file;
  late final Future<void> _ready;
  Future<void> _writes = Future.value();
  List<String> _urls = const [];
  List<String> get urls => _urls;

  static Future<File?> _open(String machine, String profile) async {
    try {
      final directory = await _files.invokeMethod<String>('filesDir');
      if (directory == null || directory.isEmpty) return null;
      final key = base64Url.encode(utf8.encode(machine));
      return File('$directory/browser-recent-$key-$profile.json');
    } catch (_) {
      return null;
    }
  }

  static bool _webAddress(String url) {
    final uri = Uri.tryParse(url);
    return uri != null &&
        (uri.scheme == 'http' || uri.scheme == 'https') &&
        uri.host.isNotEmpty &&
        uri.userInfo.isEmpty;
  }

  Future<void> _load() async {
    try {
      final file = await _file;
      if (file == null) return;
      final saved = jsonDecode(await file.readAsString());
      if (saved is! List) return;
      _urls = {
        ..._urls,
        ...saved.whereType<String>().where(_webAddress),
      }.take(_limit).toList(growable: false);
      notifyListeners();
    } catch (_) {
      // No recents file yet, or it could not be read.
    }
  }

  void visit(String url, {bool notify = true}) {
    if (!_webAddress(url) || _urls.firstOrNull == url) return;
    _urls = [url, ..._urls.where((other) => other != url)]
        .take(_limit)
        .toList(growable: false);
    if (notify) notifyListeners();
    _writes = _writes.then((_) async {
      try {
        await _ready;
        final file = await _file;
        if (file == null) return;
        final temp = await File('${file.path}.tmp').writeAsString(jsonEncode(_urls));
        await temp.rename(file.path);
      } catch (_) {
        // Keep the list for this app session even if it cannot be saved.
      }
    });
  }
}
