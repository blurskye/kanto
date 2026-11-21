import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:image/image.dart' as image;
import 'package:kanto/src/avatar_picture.dart';

void main() {
  test('a photo becomes a centre-cropped 128px JPEG under 16 KB', () async {
    final photo = image.Image(width: 600, height: 400);
    for (final pixel in photo) {
      pixel.setRgb(pixel.x * 255 ~/ 600, pixel.y * 255 ~/ 400, 100);
    }
    final value = (await pickAvatarPicture(
      picker: () async => image.encodePng(photo),
    ))!;
    expect(value, startsWith('data:image/jpeg;base64,'));
    expect(value.length, lessThanOrEqualTo(16 * 1024));
    final result = image.decodeJpg(base64Decode(value.split(',').last))!;
    expect((result.width, result.height), (128, 128));
    expect(result.getPixel(0, 0).r, closeTo(43, 5));
    expect(result.getPixel(127, 127).r, closeTo(211, 5));
  });

  test('cancelling the picker leaves the picture alone', () async {
    expect(await pickAvatarPicture(picker: () async => null), isNull);
  });

  test('non-images are rejected', () async {
    await expectLater(
      pickAvatarPicture(picker: () async => Uint8List.fromList([1, 2, 3])),
      throwsFormatException,
    );
  });
}
