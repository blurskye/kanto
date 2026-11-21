import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/composer/saved_files_page.dart';
import 'package:kanto/src/rust/api.dart' as api;

import 'support/fake_bridge.dart';

Future<void> pump(WidgetTester tester, Widget page) async {
  await tester.pumpWidget(MaterialApp(home: Scaffold(body: page)));
  await tester.pumpAndSettle();
}

final _note = api.SavedFileRow(
  directoryId: 'workspace',
  file: api.AttachmentInfo(
    id: 'notes',
    name: 'notes.md',
    contentType: 'text/markdown',
    size: BigInt.from(2048),
  ),
  kind: 'File',
  sizeLabel: '2 KB',
  imagePreview: false,
);

class _FlakyFiles extends FakeBridge {
  int reads = 0;

  @override
  Future<api.SavedFilePage> savedFiles(
    String machineId,
    String directoryId,
    String? after,
  ) async {
    if (++reads == 1) throw StateError('Private files detail');
    return super.savedFiles(machineId, directoryId, after);
  }
}

void main() {
  testWidgets('a failed files read retries quietly and shows the file', (
    tester,
  ) async {
    final bridge = _FlakyFiles()..savedFilesValue = [_note];
    await pump(
      tester,
      SavedFilesPage(
        bridge: bridge,
        machineId: 'desk',
        directoryId: 'workspace',
        onBack: () {},
      ),
    );

    expect(bridge.reads, 1);
    expect(find.textContaining('Private files detail'), findsNothing);
    expect(find.text('No saved files here'), findsNothing);
    expect(find.byType(Text), findsOneWidget); // Back is the only text.
    await tester.pump(const Duration(milliseconds: 500));

    expect(bridge.reads, 2);
    expect(find.text('notes.md'), findsOneWidget);
  });

  testWidgets('saved files show their name, kind and size, read-only', (
    tester,
  ) async {
    final bridge = FakeBridge()..savedFilesValue = [_note];
    await pump(
      tester,
      SavedFilesPage(
        bridge: bridge,
        machineId: 'desk',
        directoryId: 'workspace',
        onBack: () {},
      ),
    );

    expect(find.text('notes.md'), findsOneWidget);
    expect(find.text('File · 2 KB'), findsOneWidget);
  });

  testWidgets('a project with no saved files says so', (tester) async {
    await pump(
      tester,
      SavedFilesPage(
        bridge: FakeBridge(),
        machineId: 'desk',
        directoryId: 'workspace',
        onBack: () {},
      ),
    );

    expect(find.text('No saved files here'), findsOneWidget);
  });
}
