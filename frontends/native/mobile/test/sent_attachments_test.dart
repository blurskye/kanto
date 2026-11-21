import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/chat/attached_files.dart';
import 'package:kanto/src/chat/chat_screen.dart';
import 'package:kanto/src/chat/pending_sends.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';
import 'support/golden_fonts.dart';

class _PreviewBridge extends FakeBridge {
  _PreviewBridge({super.history});

  final reads = <bool>[];

  @override
  Future<Uint8List?> attachmentPreview(
    String machineId,
    int chatId,
    String id,
    bool expanded,
  ) async {
    expect((machineId, chatId, id), ('machine-1', 7, 'image-1'));
    reads.add(expanded);
    if (reads.length == 1 || expanded) {
      throw StateError('private preview detail');
    }
    return Uint8List.fromList([1, 2, 3]);
  }
}

void main() {
  setUpAll(loadPhoneFonts);

  Future<void> decode(WidgetTester tester) async {
    // The engine decodes outside the widget test's virtual clock.
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 80)),
    );
    await tester.pumpAndSettle();
  }

  final image = api.AttachmentInfo(
    id: 'image-1',
    name: '研究.png',
    contentType: 'image/png',
    size: BigInt.from(42),
  );
  final document = api.AttachmentInfo(
    id: 'doc-1',
    name: 'notes.txt',
    contentType: 'text/plain',
    size: BigInt.from(12),
  );

  Future<void> pumpHistory(WidgetTester tester, FakeBridge bridge) async {
    tester.view.physicalSize = const Size(390, 844);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.dark),
        debugShowCheckedModeBanner: false,
        home: ChatScreen(
          bridge: bridge,
          machineId: 'machine-1',
          chatId: 7,
          title: 'Chat',
          pendingSends: PendingSends(),
        ),
      ),
    );
    await tester.pump();
    await decode(tester);
  }

  testWidgets('file-only history wraps files without draft remove controls', (
    tester,
  ) async {
    final bridge = FakeBridge(
      history: api.ChatHistory(
        rows: [
          api.ChatRow.user(
            steered: false,
            id: 'm:7',
            text: '',
            attachments: [
              document,
              api.AttachmentInfo(
                id: 'doc-2',
                name: 'other.txt',
                contentType: 'text/plain',
                size: BigInt.one,
              ),
              api.AttachmentInfo(
                id: 'doc-3',
                name: 'third.txt',
                contentType: 'text/plain',
                size: BigInt.one,
              ),
            ],
          ),
        ],
        nextBefore: null,
        activeRun: null,
      ),
    );
    await pumpHistory(tester, bridge);
    expect(find.byType(SentAttachments), findsOneWidget);
    expect(find.text('notes.txt'), findsOneWidget);
    expect(find.byTooltip('Remove notes.txt'), findsNothing);
    expect(
      tester.getTopLeft(find.text('third.txt')).dy,
      greaterThan(tester.getTopLeft(find.text('notes.txt')).dy),
    );
    expect(tester.takeException(), isNull);
  });

  testWidgets('restored images show a thumbnail and open an expanded preview', (
    tester,
  ) async {
    final bridge =
        FakeBridge(
            history: api.ChatHistory(
              rows: [
                api.ChatRow.user(
                  steered: false,
                  id: 'm:7',
                  text: 'Look at this',
                  attachments: [image],
                ),
              ],
              nextBefore: null,
              activeRun: null,
            ),
          )
          ..previewBytes = base64Decode(
            'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=',
          );
    await pumpHistory(tester, bridge);
    expect(find.text('Look at this'), findsOneWidget);
    expect(find.byType(Image), findsOneWidget);
    await tester.tap(find.text('研究.png'));
    await tester.pump();
    await decode(tester);
    expect(find.byType(InteractiveViewer), findsOneWidget);
    await tester.tap(find.byTooltip('Close preview'));
    await tester.pumpAndSettle();
    expect(find.byType(SentAttachments), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('thumbnail read and decode problems leave the tile usable', (
    tester,
  ) async {
    final photo = api.AttachmentInfo(
      id: image.id,
      name: 'photo.png',
      contentType: image.contentType,
      size: image.size,
    );
    final bridge = _PreviewBridge(
      history: api.ChatHistory(
        rows: [
          api.ChatRow.user(
            steered: false,
            id: 'm:7',
            text: '',
            attachments: [photo],
          ),
        ],
        nextBefore: null,
        activeRun: null,
      ),
    );
    await pumpHistory(tester, bridge);
    expect(bridge.reads, [false]);
    await tester.pump(const Duration(seconds: 1));
    await decode(tester);
    expect(bridge.reads, [false, false]);
    expect(find.text('photo.png'), findsOneWidget);
    expect(find.text('Preview unavailable'), findsNothing);
    expect(find.text('Retry preview'), findsNothing);
    expect(find.textContaining('private preview detail'), findsNothing);
    if (const bool.fromEnvironment('captureFeedback')) {
      await expectLater(
        find.byType(Overlay).first,
        matchesGoldenFile('goldens/quiet_attachment.png'),
      );
    }
    await tester.tap(find.text('photo.png'));
    await tester.pumpAndSettle();
    expect(bridge.reads, [false, false, true]);
    expect(find.text("Couldn't open the preview. Try again."), findsOneWidget);
    expect(find.textContaining('private preview detail'), findsNothing);
    await tester.tap(find.byTooltip('Close preview'));
    await tester.pumpAndSettle();
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump(const Duration(seconds: 8));
    expect(bridge.reads, [false, false, true]);
    expect(tester.takeException(), isNull);
  });
}
