import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/chat/script_card.dart';
import 'package:kanto/src/color_tokens.dart';
import 'package:kanto/src/icons.dart';
import 'package:kanto/src/rust/api.dart';
import 'package:kanto/src/theme.dart';

import 'support/script_fixture.dart';

void main() {
  testWidgets('script code copy keeps clipboard and feedback', (tester) async {
    String? copied;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          copied = call.arguments['text'] as String;
        }
        return null;
      },
    );
    addTearDown(
      () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      ),
    );
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: ScriptCard(
              script: recordedScript,
              expanded: true,
              onToggle: () {},
            ),
          ),
        ),
      ),
    );
    // The enlarged target works away from the small icon, too.
    await tester.tapAt(
      tester.getTopLeft(find.byTooltip('Copy script')) + const Offset(1, 1),
    );
    await tester.pump();
    expect(copied, recordedScript.code);
    expect(find.byTooltip('Copied'), findsOneWidget);
    await tester.pump(const Duration(milliseconds: 1600));
    expect(find.byTooltip('Copy script'), findsOneWidget);
  });

  testWidgets('the script head folds and unfolds', (tester) async {
    var expanded = true;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: StatefulBuilder(
              builder: (context, setState) => ScriptCard(
                script: recordedScript,
                expanded: expanded,
                onToggle: () => setState(() => expanded = !expanded),
              ),
            ),
          ),
        ),
      ),
    );
    expect(find.text('Output'), findsOneWidget);
    await tester.tap(find.textContaining('Ran a script'));
    await tester.pumpAndSettle();
    expect(find.text('Output'), findsNothing);
    await tester.tap(find.textContaining('Ran a script'));
    await tester.pumpAndSettle();
    expect(find.text('Output'), findsOneWidget);
  });

  testWidgets('failed count only appears when a nested call failed', (
    tester,
  ) async {
    for (final failed in [false, true]) {
      final script = ToolScript(
        code: recordedScript.code,
        output: recordedScript.output,
        recorded: true,
        calls: [
          ScriptCall(
            name: 'file.read',
            target: 'notes',
            failed: failed,
            pending: false,
            error: failed ? 'private call marker' : null,
          ),
        ],
      );
      await tester.pumpWidget(
        MaterialApp(
          theme: kantoTheme(Brightness.light),
          home: Scaffold(
            body: SingleChildScrollView(
              child: ScriptCard(
                script: script,
                expanded: true,
                onToggle: () {},
              ),
            ),
          ),
        ),
      );
      expect(find.text('1 failed'), failed ? findsOneWidget : findsNothing);
      final icon = tester.element(
        find.descendant(
          of: find.byKey(const ValueKey('script-calls')),
          matching: find.byType(WebIcon),
        ),
      );
      final colors = KantoColors.of(icon);
      expect(
        DefaultTextStyle.of(icon).style.color,
        failed ? colors.danger : colors.success,
      );
      expect(find.text('notes'), findsOneWidget);
      expect(find.textContaining('private call marker'), findsNothing);
      expect(find.byTooltip('Copy script'), findsOneWidget);
      expect(find.byTooltip('Copy script output'), findsOneWidget);
      expect(find.text('Show all 13 lines'), findsOneWidget);
    }
  });

  testWidgets('Show all expands the complete recorded output', (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: ScriptCard(
              script: recordedScript,
              expanded: true,
              onToggle: () {},
            ),
          ),
        ),
      ),
    );
    final output = find.byKey(const ValueKey('script-output'));
    expect(tester.widget<SelectableText>(output).data!.split('\n').length, 8);
    await tester.ensureVisible(find.text('Show all 13 lines'));
    await tester.tap(find.text('Show all 13 lines'));
    await tester.pumpAndSettle();
    expect(tester.widget<SelectableText>(output).data, recordedScript.output);
    expect(find.text('Show less'), findsOneWidget);
  });
}
