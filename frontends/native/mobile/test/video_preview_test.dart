import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/chat/video_preview.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';
import 'support/golden_fonts.dart';

void main() {
  setUpAll(loadPhoneFonts);
  const channel = MethodChannel('bot.kanto.flutter/media');
  late Directory cache;

  setUp(() async {
    cache = await Directory.systemTemp.createTemp('kanto-video-test-');
  });
  tearDown(() async {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, null);
    await cache.delete(recursive: true);
  });

  Future<void> open(WidgetTester tester, FakeBridge bridge) async {
    tester.view.physicalSize = const Size(390, 844);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.dark),
        debugShowCheckedModeBanner: false,
        home: Builder(
          builder: (context) => Scaffold(
            body: TextButton(
              onPressed: () => Navigator.push<void>(
                context,
                MaterialPageRoute(
                  builder: (_) => VideoPreview(
                    bridge: bridge,
                    machineId: 'm',
                    chatId: 1,
                    file: api.AttachmentInfo(
                      id: 'video',
                      name: 'clip.mp4',
                      contentType: 'video/mp4',
                      size: BigInt.from(4),
                    ),
                  ),
                ),
              ),
              child: const Text('Open video'),
            ),
          ),
        ),
      ),
    );
    await tester.tap(find.text('Open video'));
    await tester.pump();
  }

  testWidgets(
    'video downloads chunks, plays the complete file and removes it',
    (tester) async {
      final bridge = FakeBridge();
      String? playedPath;
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
            if (call.method == 'cacheDir') return cache.path;
            if (call.method == 'playVideo') {
              playedPath = (call.arguments as Map)['path'] as String;
              expect(await File(playedPath!).readAsBytes(), bridge.videoBytes);
              expect((call.arguments as Map)['name'], 'clip.mp4');
            }
            return null;
          });
      await open(tester, bridge);
      for (var i = 0; i < 30; i++) {
        await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 10)),
        );
        await tester.pump();
      }
      await tester.pumpAndSettle();
      expect(bridge.videoOffsets, [BigInt.zero, BigInt.two]);
      expect(playedPath, isNotNull);
      expect(await tester.runAsync(() => File(playedPath!).exists()), isFalse);
      expect(find.text('Open video'), findsOneWidget);
    },
  );

  testWidgets('video failure shows one safe toast and can be retried', (
    tester,
  ) async {
    final bridge = FakeBridge()..videoBytes = [1];
    var played = false;
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (call) async {
          if (call.method == 'cacheDir') return cache.path;
          if (call.method == 'playVideo') played = true;
          return null;
        });
    await open(tester, bridge);
    for (var i = 0; i < 30; i++) {
      await tester.runAsync(
        () => Future<void>.delayed(const Duration(milliseconds: 10)),
      );
      await tester.pump();
    }
    await tester.pumpAndSettle();
    const message = "Couldn't play the video. Try again.";
    expect(find.text(message), findsOneWidget);
    expect(find.textContaining('download was incomplete'), findsNothing);
    expect(find.text('Loading video…'), findsNothing);
    if (const bool.fromEnvironment('captureFeedback')) {
      await expectLater(
        find.byType(Overlay).first,
        matchesGoldenFile('goldens/video_feedback.png'),
      );
    }
    expect(played, isFalse);
    expect(await tester.runAsync(() => cache.list().isEmpty), isTrue);

    bridge.videoBytes = [1, 2, 3, 4];
    await tester.tap(find.text('Retry'));
    await tester.pump();
    expect(find.text(message), findsNothing);
    for (var i = 0; i < 30; i++) {
      await tester.runAsync(
        () => Future<void>.delayed(const Duration(milliseconds: 10)),
      );
      await tester.pump();
    }
    await tester.pumpAndSettle();
    expect(played, isTrue);
    expect(find.text('Open video'), findsOneWidget);
  });
}
