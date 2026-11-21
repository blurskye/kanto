import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/context_memory_page.dart';
import 'package:kanto/src/settings/quota_usage_page.dart';
import 'package:kanto/src/settings/settings_widgets.dart';
import 'package:kanto/src/settings/phone_settings_detail.dart';

import 'support/fake_bridge.dart';

Future<void> pump(WidgetTester tester, Widget page) async {
  await tester.pumpWidget(MaterialApp(home: page));
  await tester.pumpAndSettle();
}

class _QuotaReadBridge extends FakeBridge {
  bool rejectReads = false;
  int rangeReads = 0;
  int summaryReads = 0;

  @override
  Future<List<api.UsageRangeChoice>> usageRanges() async {
    rangeReads++;
    if (rejectReads) throw StateError('private ranges');
    return super.usageRanges();
  }

  @override
  Future<api.UsageSummary> usageSummary({
    required String machineId,
    required int days,
    String? providerId,
    String search = '',
  }) async {
    summaryReads++;
    if (rejectReads) throw StateError('private usage');
    return super.usageSummary(
      machineId: machineId,
      days: days,
      providerId: providerId,
      search: search,
    );
  }
}

void main() {
  testWidgets('failed usage refresh keeps ranges, filters and last report', (
    tester,
  ) async {
    final bridge = _QuotaReadBridge();
    await pump(tester, QuotaUsagePage(bridge: bridge, machineId: 'machine-a'));
    await tester.tap(find.text('7 days'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Filters'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'work');
    await tester.tap(find.text('Apply'));
    await tester.pumpAndSettle();
    bridge.rejectReads = true;
    await tester
        .widget<PhoneSettingsDetail>(find.byType(PhoneSettingsDetail))
        .onRefresh!();
    await tester.pump();
    expect(find.text('7 days'), findsOneWidget);
    expect(find.text('Filters •'), findsOneWidget);
    expect(find.text('0 requests'), findsOneWidget);
    expect(find.textContaining('private'), findsNothing);
    expect(find.text('Retry'), findsNothing);
    bridge.rejectReads = false;
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(bridge.rangeReads, 3);
    expect(bridge.summaryReads, 5);
    expect(bridge.usageQueries.last.days, 7);
    expect(bridge.usageQueries.last.search, 'work');
  });

  testWidgets('quota shows the totals and each account with its plan', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..usageSummaryValue = api.UsageSummary(
        requests: 12,
        succeeded: 10,
        failed: 2,
        inputTokens: 1000,
        outputTokens: null,
        costs: ['USD 0.42'],
        buckets: [],
        providers: [],
        truncated: false,
      )
      ..usageAccountsValue = [
        api.UsageAccountRow(
          accountId: 'work-key',
          providerId: 'openai',
          providerLabel: 'OpenAI',
          label: 'Work key',
          plan: 'Pro',
          enabled: true,
        ),
      ];
    await pump(tester, QuotaUsagePage(bridge: bridge, machineId: 'machine-a'));

    expect(find.text('12 requests'), findsOneWidget);
    await tester.ensureVisible(find.text('Report details'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Report details'));
    await tester.pumpAndSettle();
    expect(find.text('12'), findsOneWidget);
    expect(find.text('1000'), findsOneWidget);
    expect(find.text('Not reported'), findsOneWidget);
    expect(find.text('USD 0.42'), findsOneWidget);
    expect(find.text('Work key'), findsOneWidget);
    expect(find.text('OpenAI · Pro'), findsOneWidget);
  });

  testWidgets('choosing a range asks for that many days', (tester) async {
    final bridge = FakeBridge();
    await pump(tester, QuotaUsagePage(bridge: bridge, machineId: 'machine-a'));

    await tester.tap(find.text('7 days'));
    await tester.pumpAndSettle();

    expect(bridge.usageSummaryDays.last, 7);
  });

  testWidgets(
    'the memory page shows the mode, the budget and the memory file',
    (tester) async {
      final bridge = FakeBridge()
        ..memorySettingsValue = api.MemorySettingsView(
          revision: 4,
          mode: 'file',
          modeLabel: 'Memory file only',
          modeHelp: 'One memory file that every chat reads.',
          budgetTokens: 2048,
        )
        ..memoryFileValue = 'Prefer short answers.';
      await pump(
        tester,
        ContextMemoryPage(bridge: bridge, machineId: 'machine-a'),
      );

      expect(find.text('Memory mode'), findsOneWidget);
      expect(find.text('Memory file only'), findsOneWidget);
      expect(find.text('2048'), findsOneWidget);
      expect(find.text('Tokens per lookup'), findsOneWidget);
      expect(find.text('Prefer short answers.'), findsOneWidget);
    },
  );

  testWidgets('a page the phone does not offer says why', (tester) async {
    await pump(
      tester,
      const SettingsUnsupportedPage(
        title: 'Media & voice',
        reason: 'The phone cannot record or play voice or media yet.',
      ),
    );

    expect(find.text('Media & voice'), findsOneWidget);
    expect(
      find.text('The phone cannot record or play voice or media yet.'),
      findsOneWidget,
    );
  });
}
