import 'dart:convert';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:image/image.dart' as image;

typedef AvatarImagePicker = Future<Uint8List?> Function();

/// A cancelled selection leaves the editor unchanged. Only bounded raster data
/// crosses the bridge; the selected path never does.
Future<String?> pickAvatarPicture({AvatarImagePicker? picker}) async {
  final bytes = await (picker ?? _pickImage)();
  return bytes == null ? null : compute(_jpegPicture, bytes);
}

Future<Uint8List?> _pickImage() async {
  final files = await FilePicker.pickFiles(type: FileType.image);
  if (files.isEmpty) return null;
  final path = files.first.path;
  if (path == null) throw const FormatException();
  return File(path).readAsBytes();
}

String _jpegPicture(Uint8List bytes) {
  image.Image? decoded;
  try {
    decoded = image.decodeImage(bytes);
  } catch (_) {
    throw const FormatException();
  }
  if (decoded == null) throw const FormatException();
  final source = image.bakeOrientation(decoded);
  final side = source.width < source.height ? source.width : source.height;
  final square = image.copyCrop(
    source,
    x: (source.width - side) ~/ 2,
    y: (source.height - side) ~/ 2,
    width: side,
    height: side,
  );
  final resized = image.copyResize(
    square,
    width: 128,
    height: 128,
    interpolation: image.Interpolation.average,
  );
  final background = image.Image(width: 128, height: 128);
  image.fill(background, color: image.ColorRgb8(238, 238, 238));
  image.compositeImage(background, resized);
  for (final quality in [75, 50, 30]) {
    final value =
        'data:image/jpeg;base64,${base64Encode(image.encodeJpg(background, quality: quality))}';
    if (value.length <= 16 * 1024) return value;
  }
  throw const FormatException();
}
