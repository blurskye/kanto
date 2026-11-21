import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/chat/message_views.dart';
import 'package:kanto/src/chat/tool_views.dart';
import 'package:kanto/src/rust/api.dart';
import 'package:kanto/src/theme.dart';
import 'package:url_launcher_platform_interface/url_launcher_platform_interface.dart';

import 'support/golden_fonts.dart';

class _Launcher extends UrlLauncherPlatform {
  final opened = <String>[];
  @override
  get linkDelegate => null;
  @override
  Future<bool> launchUrl(String url, LaunchOptions options) async {
    opened.add(url);
    return true;
  }
}

void main() {
  if (autoUpdateGoldenFiles) setUpAll(loadPhoneFonts);
  testWidgets(
    'a failed captured start keeps its status without its recorded note',
    (tester) async {
      const note = 'Child authority is no longer enabled.';
      if (autoUpdateGoldenFiles) {
        tester.view.physicalSize = const Size(390, 300);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);
      }
      await tester.pumpWidget(
        MaterialApp(
          theme: kantoTheme(Brightness.dark),
          debugShowCheckedModeBanner: false,
          home: Scaffold(
            body: ToolLine(
              title: 'Delegate',
              target: 'Atlas',
              state: ToolState.failed,
              details:
                  '$note\n\nRaw presentation:\n{"version":1,"kind":"delegate","title":"Delegate","arguments":{"agent_id":"Atlas","task":"Check the sources","background":true}}',
              durationMs: null,
              shown: true,
              onTap: () {},
            ),
          ),
        ),
      );
      expect(
        find.text('Spawned agent · Atlas · Check the sources'),
        findsOneWidget,
      );
      expect(find.text(note), findsNothing);
      if (autoUpdateGoldenFiles) {
        await expectLater(
          find.byType(MaterialApp),
          matchesGoldenFile('goldens/capture_failed_worker.png'),
        );
      }
      expect(find.text('Failed'), findsOneWidget);
      expect(tester.widget<InkWell>(find.byType(InkWell)).onTap, isNull);
    },
  );

  testWidgets('error notices stay out of the transcript', (tester) async {
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: NoticeLine(text: 'Private run reason', kind: NoticeKind.error),
        ),
      ),
    );
    expect(find.text('Private run reason'), findsNothing);
  });

  testWidgets('other Delegate calls keep their ordinary disclosure', (
    tester,
  ) async {
    var tapped = false;
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.light),
        home: Scaffold(
          body: ToolLine(
            title: 'Delegate',
            target: 'Sisyphus',
            state: ToolState.succeeded,
            details:
                'ok\n\nRaw presentation:\n{"kind":"delegate","arguments":{"run_id":"sources-run","message":"Continue"}}',
            durationMs: null,
            shown: false,
            onTap: () => tapped = true,
          ),
        ),
      ),
    );
    await tester.tap(find.text('Delegate Sisyphus'));
    expect(tapped, isTrue);
  });

  test(
    'returned URLs reject credentials, non-web schemes and ambiguous authority',
    () {
      expect(
        safeSourceUrl('https://example.org/research')?.host,
        'example.org',
      );
      for (final url in [
        'javascript:alert(1)',
        'https://user:secret@example.org',
        '//example.org',
        'https://example.org/a b',
        r'https://example.org\other',
        'https://example.org:99999',
      ]) {
        expect(safeSourceUrl(url), isNull);
      }
    },
  );

  testWidgets('a safe returned source opens through the platform launcher', (
    tester,
  ) async {
    final previous = UrlLauncherPlatform.instance;
    final launcher = _Launcher();
    UrlLauncherPlatform.instance = launcher;
    addTearDown(() => UrlLauncherPlatform.instance = previous);
    final details =
        'Raw presentation:\n${jsonEncode({
          'kind': 'search',
          'sources': {
            'links': [
              {'title': 'Safe', 'url': 'https://example.org/research'},
              {'title': 'Unsafe', 'url': 'javascript:alert(1)'},
            ],
          },
        })}';
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.light),
        home: Scaffold(
          body: ToolLine(
            title: 'Search',
            target: null,
            state: ToolState.succeeded,
            details: details,
            durationMs: null,
            shown: true,
            onTap: () {},
          ),
        ),
      ),
    );
    await tester.tap(find.text('Safe'));
    await tester.pump();
    expect(launcher.opened, ['https://example.org/research']);
    await tester.tap(find.text('Unsafe'));
    expect(launcher.opened.length, 1);
  });

  testWidgets('a captured search with a provider title shows returned links', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ToolLine(
            title: 'Claude web search',
            target: null,
            state: ToolState.succeeded,
            details:
                'Raw presentation:\n{"kind":"search","sources":{"links":[{"title":"Source","url":"https://example.org/research"}]}}',
            durationMs: null,
            shown: true,
            onTap: () {},
          ),
        ),
      ),
    );
    expect(find.text('Source'), findsOneWidget);
    expect(find.text('https://example.org/research'), findsOneWidget);
  });

  testWidgets('the failed group count has the mock eight-pixel gap', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.light),
        home: Scaffold(
          body: ToolGroupHeader(
            summary: 'Ran 1 command',
            failed: 1,
            expanded: false,
            onTap: () {},
          ),
        ),
      ),
    );
    expect(
      tester.getRect(find.text('1 failed')).left -
          tester.getRect(find.text('Ran 1 command')).right,
      8,
    );
  });

  testWidgets('Minimal hides status, chevron and output until tapped', (
    tester,
  ) async {
    var open = false;
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.light),
        home: Scaffold(
          body: StatefulBuilder(
            builder: (context, setState) => ToolLine(
              title: 'Search',
              target: 'sources',
              state: ToolState.succeeded,
              details: 'result\n\nRaw presentation:\n{"kind":"search"}',
              durationMs: null,
              shown: open,
              minimal: !open,
              onTap: () => setState(() => open = !open),
            ),
          ),
        ),
      ),
    );
    expect(find.text('Done'), findsNothing);
    expect(find.byType(SelectableText), findsNothing);
    await tester.tap(find.byType(InkWell));
    await tester.pumpAndSettle();
    expect(find.text('Done'), findsOneWidget);
    expect(find.text('Raw output'), findsOneWidget);
    await tester.tap(find.text('Raw output'));
    await tester.pumpAndSettle();
    expect(
      find.text('result\n\nRaw presentation:\n{"kind":"search"}'),
      findsOneWidget,
    );
  });

  final output = '${'x' * 300} END';

  testWidgets('a failed call shows its output only when opened', (
    tester,
  ) async {
    if (autoUpdateGoldenFiles) {
      tester.view.physicalSize = const Size(390, 300);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
    }
    var shown = false;
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.dark),
        debugShowCheckedModeBanner: false,
        home: Scaffold(
          body: StatefulBuilder(
            builder: (context, setState) => ToolLine(
              title: 'Run command',
              target: 'cargo test',
              state: ToolState.failed,
              details: output,
              durationMs: null,
              shown: shown,
              onTap: () => setState(() => shown = !shown),
            ),
          ),
        ),
      ),
    );
    await tester.pump();

    expect(find.text('Failed'), findsOneWidget);
    expect(find.byType(SelectableText), findsNothing);
    if (autoUpdateGoldenFiles) {
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/capture_failed_tool.png'),
      );
    }

    await tester.tap(find.byType(InkWell));
    await tester.pumpAndSettle();

    // Opened: the whole output.
    final text = tester
        .widget<SelectableText>(find.byType(SelectableText))
        .data!;
    expect(text, output);
  });

  testWidgets('inspecting failed output keeps an emoji whole', (tester) async {
    final emojiOutput = '${'x' * 279}😀 END';
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.light),
        home: Scaffold(
          body: ToolLine(
            title: 'Run command',
            target: null,
            state: ToolState.failed,
            details: emojiOutput,
            durationMs: null,
            shown: true,
            onTap: () {},
          ),
        ),
      ),
    );
    await tester.pump();

    final text = tester
        .widget<SelectableText>(find.byType(SelectableText))
        .data!;
    expect(text, emojiOutput);
  });
}
