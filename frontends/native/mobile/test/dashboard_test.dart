// The phone dashboard's behaviour: live counts, row actions, the sheets, the
// timeline and the Running and Done lists, across two machines.
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/bot_avatar.dart';
import 'package:kanto/src/dashboard/dashboard_screen.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/schedules_page.dart';
import 'package:kanto/src/theme.dart';

import 'support/dashboard_fixture.dart';
import 'support/golden_fonts.dart';

class _Bridge extends DashboardBridge {
  final historyCalls = <(String, int)>[];
  final failHistoryOnce = <(String, int)>{};
  bool failStop = false;
  bool failAnswer = false;

  @override
  Future<void> answerQuestion(
    String machineId,
    int chatId,
    String questionId,
    List<List<int>> selected,
    List<String> other,
  ) async {
    if (failAnswer) throw 'Private answer detail';
    return super.answerQuestion(machineId, chatId, questionId, selected, other);
  }

  @override
  Future<void> answerBotAsk(String machineId, String askId, bool allow) async {
    if (failAnswer) throw 'Private answer detail';
    await super.answerBotAsk(machineId, askId, allow);
  }

  @override
  Future<api.RunHistoryPage> runsList(
    String machineId, {
    required int from,
    required int to,
    int? before,
    required int limit,
  }) async {
    final key = (machineId, from);
    historyCalls.add(key);
    if (failHistoryOnce.remove(key)) throw 'Private history detail';
    return super.runsList(
      machineId,
      from: from,
      to: to,
      before: before,
      limit: limit,
    );
  }

  @override
  Future<void> stopRun(String machineId, String runId) async {
    await super.stopRun(machineId, runId);
    if (failStop) throw 'Private stop detail';
  }
}

/// Opens the dashboard over a host page; the chat it closes with lands in [opened].
class _Host {
  DashboardChat? opened;
  bool closed = false;
}

Future<_Host> _open(
  WidgetTester tester,
  DashboardBridge bridge, {
  DashboardAsk? markAsk,
}) async {
  tester.view.physicalSize = const Size(390, 844);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  final host = _Host();
  await tester.pumpWidget(
    MaterialApp(
      debugShowCheckedModeBanner: false,
      theme: kantoTheme(Brightness.dark),
      home: Builder(
        builder: (context) => TextButton(
          onPressed: () async {
            host.opened = await Navigator.of(context).push<DashboardChat>(
              PageRouteBuilder(
                pageBuilder: (_, animation, secondaryAnimation) =>
                    DashboardScreen(
                      bridge: bridge,
                      machines: dashboardMachines,
                      clock: () => dashboardNow,
                      offsetMinutes: 0,
                      markAsk: markAsk,
                    ),
              ),
            );
            host.closed = true;
          },
          child: const Text('host'),
        ),
      ),
    ),
  );
  await tester.tap(find.text('host'));
  await _settle(tester);
  return host;
}

Future<void> _settle(WidgetTester tester) async {
  await tester.pump();
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 600));
}

Future<void> _scrollTo(WidgetTester tester, Finder finder) async {
  await tester.scrollUntilVisible(
    finder,
    200,
    scrollable: find.byType(Scrollable).first,
  );
  await _settle(tester);
}

void main() {
  setUpAll(loadPhoneFonts);

  testWidgets('counts every machine and folds past four rows', (tester) async {
    final bridge = DashboardBridge();
    await _open(tester, bridge);
    expect(bridge.watched, ['a', 'b'], reason: 'one stream per machine');
    expect(find.text('15 need you'), findsOneWidget);
    expect(find.text('Kanto'), findsWidgets);
    expect(find.text('Sisyphus · Research lab'), findsOneWidget);
    expect(
      find.textContaining('Kanto wants to run a command'),
      findsOneWidget,
    );
    expect(
      find.textContaining('Research companion wants to push to Research lab'),
      findsOneWidget,
    );
    final headline = find.textContaining('Kanto wants to run a command');
    final command = find.text('git push origin harness/compaction');
    expect(command, findsOneWidget);
    final top = tester.getTopLeft(headline).dy;
    final bottom = tester.getTopLeft(command).dy;
    expect(
      tester.widgetList<Text>(find.text('Kanto')).where((text) {
        final y = tester.getTopLeft(find.byWidget(text)).dy;
        return y > top && y < bottom;
      }),
      hasLength(1),
    );
    expect(find.text('Allow…'), findsOneWidget, reason: 'a long command');
    expect(find.text('Waiting'), findsNothing, reason: 'one band shown');
    await tester.tap(find.text('11 more'));
    await _settle(tester);
    expect(find.text('Show less'), findsOneWidget);
    expect(find.text('Confirm'), findsNothing);
    for (final band in ['Waiting', 'Broken', 'Results', 'Upkeep']) {
      expect(find.text(band), findsOneWidget, reason: band);
    }
    expect(find.textContaining('Kanto · Telegram'), findsOneWidget);
    expect(find.text('arXiv answered 503 three times.'), findsNothing);
  });

  testWidgets('typed changes do not double-count or duplicate copy rows', (
    tester,
  ) async {
    final bridge = DashboardBridge();
    final feed = bridge.feeds['a']!;
    bridge.feeds['a'] = api.AttentionFeed(
      count: feed.count + 1,
      rows: [
        ...feed.rows,
        const api.AttentionRow(
          eventId: 'changes:rev',
          kind: api.AttentionKind.changes(
            botId: 'kanto',
            projectId: 'dir-kanto',
            revision: 'rev',
            files: 3,
            added: 48,
            removed: 12,
          ),
          since: 10,
          seen: false,
        ),
      ],
    );
    await _open(tester, bridge);
    expect(find.text('15 need you'), findsOneWidget);
    await tester.tap(find.text('11 more'));
    await _settle(tester);
    await _scrollTo(tester, find.text('3 files on bot/kanto/settings'));
    expect(find.text('3 files on bot/kanto/settings'), findsOneWidget);
  });

  testWidgets('the count and list follow the event stream', (tester) async {
    final bridge = DashboardBridge();
    await _open(tester, bridge);
    bridge.feeds['a'] = const api.AttentionFeed(rows: [], count: 0);
    bridge.machineUpdates.add(
      const api.MachineUpdate.attentionChanged(count: 0),
    );
    await tester.pump(const Duration(milliseconds: 400));
    await _settle(tester);
    expect(find.text('5 need you'), findsOneWidget);
    expect(find.text('Sisyphus · Kanto'), findsNothing);
    bridge.feeds['b'] = const api.AttentionFeed(rows: [], count: 0);
    bridge.changes['a'] = [];
    bridge.machineUpdates.add(
      const api.MachineUpdate.attentionChanged(count: 0),
    );
    await tester.pump(const Duration(milliseconds: 400));
    await _settle(tester);
    expect(find.textContaining('need you'), findsNothing);
    expect(find.text('Nothing needs you.'), findsOneWidget);
    expect(
      find.text('4 running · next: Evening paper digest at 16:30'),
      findsOneWidget,
    );
  });

  testWidgets('a reconnect baseline refreshes only its own machine', (
    tester,
  ) async {
    final bridge = DashboardBridge();
    await _open(tester, bridge);
    bridge.feeds['a'] = const api.AttentionFeed(rows: [], count: 0);
    bridge.feeds['b'] = const api.AttentionFeed(rows: [], count: 0);
    bridge.machineUpdates.add(
      const api.MachineUpdate.dataChanged(
        machineId: 'a',
        domain: api.PhoneChangeDomain.all,
      ),
    );
    await _settle(tester);
    expect(find.text('5 need you'), findsOneWidget);
    expect(find.text('Sisyphus · Kanto'), findsNothing);
  });

  testWidgets('bot asks open long commands in chat before answering', (
    tester,
  ) async {
    final bridge = DashboardBridge();
    final host = await _open(tester, bridge);
    Finder action(String id, String label) => find.descendant(
      of: find.byKey(ValueKey('bot-ask:$id')),
      matching: find.text(label),
    );

    expect(action('push', 'Allow'), findsOneWidget);
    await tester.tap(action('push', 'Deny'));
    await _settle(tester);
    expect(bridge.botAskAnswers, [(askId: 'push', allow: false)]);

    expect(action('cache', 'Allow'), findsNothing);
    await tester.tap(action('cache', 'Allow…'));
    await _settle(tester);
    expect(host.opened?.chatId, 8);
    expect(bridge.botAskAnswers, hasLength(1));
    await _open(tester, bridge, markAsk: (machineId: host.opened!.machineId, askId: 'cache'));
    if (autoUpdateGoldenFiles) {
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/capture_dashboard_ask_marked.png'),
      );
    }
    await tester.tap(action('cache', 'Allow'));
    await _settle(tester);
    expect(bridge.botAskAnswers.last, (askId: 'cache', allow: true));
    expect(bridge.answers, isEmpty);
  });

  testWidgets('answer refusals distinguish questions from bot asks', (
    tester,
  ) async {
    await _open(tester, _Bridge()..failAnswer = true);
    await tester.tap(find.text('Answer').at(1));
    await _settle(tester);
    await tester.tap(find.text('2026'));
    await _settle(tester);
    expect(find.text("Couldn't send your answer. Try again."), findsOneWidget);
    await tester.tap(find.text('Deny').first);
    await _settle(tester);
    expect(find.text("Couldn't send. Try again."), findsOneWidget);
    expect(find.text('Private answer detail'), findsNothing);
  });

  testWidgets('a choice answers in its sheet; Other… opens the chat', (
    tester,
  ) async {
    final bridge = DashboardBridge();
    final host = await _open(tester, bridge);
    await tester.tap(find.text('Answer').at(1));
    await _settle(tester);
    expect(find.text('2025 or 2026 split for the holdout set?'), findsWidgets);
    await tester.tap(find.text('2026'));
    await _settle(tester);
    expect(bridge.answers.single.questionId, 'split');
    expect(bridge.answers.single.selected, [
      [1],
    ]);
    await tester.tap(find.text('Answer').at(1));
    await _settle(tester);
    await tester.tap(find.text('Other…'));
    await _settle(tester);
    expect(host.opened, (machineId: 'b', chatId: 5, title: 'Holdout baseline'));
  });

  testWidgets(
    'a refusal adds one toast and keeps the action; merge only when allowed',
    (tester) async {
      final bridge = DashboardBridge()..refuse = 'The token was revoked.';
      await _open(tester, bridge);
      await tester.tap(find.text('11 more'));
      await _settle(tester);
      await _scrollTo(tester, find.text('Reconnect'));
      await tester.tap(find.text('Reconnect'));
      await _settle(tester);
      const message = "Couldn't reconnect. Try again.";
      expect(find.text(message), findsOneWidget);
      expect(find.text('The token was revoked.'), findsNothing);
      expect(find.textContaining('Kanto · Telegram'), findsOneWidget);
      expect(bridge.reconnected, isEmpty);

      bridge.refuse = null;
      bridge.refuseList.add('a');
      bridge.feeds['a'] = api.AttentionFeed(
        rows: bridge.feeds['a']!.rows
            .where((row) => row.eventId != 'connector:telegram')
            .toList(),
        count: 10,
      );
      await tester.tap(find.text('Reconnect'));
      await _settle(tester);
      expect(bridge.reconnected, ['telegram']);
      expect(find.text(message), findsNothing);
      expect(find.text('Reconnect'), findsOneWidget);
      bridge.refuseList.clear();
      await tester.pump(const Duration(seconds: 1));
      await _settle(tester);
      expect(find.text('Reconnect'), findsNothing);
      expect(bridge.reconnected, ['telegram']);
      expect(find.text(message), findsNothing);

      await _scrollTo(tester, find.text('Merge'));
      expect(find.text('Review'), findsOneWidget);
      await tester.tap(find.text('Merge'));
      await _settle(tester);
      expect(bridge.merged, ['kanto:dir-kanto']);
      bridge.changes['a'] = [
        api.BotChangeInfo(
          botId: 'research',
          projectId: 'dir-research',
          path: '/copies/research',
          worktree: false,
          files: 6,
          added: 3,
          removed: 1,
          paths: const [],
          updatedAt: ago(5),
        ),
      ];
      bridge.machineUpdates.add(
        const api.MachineUpdate.attentionChanged(count: 0),
      );
      await tester.pump(const Duration(milliseconds: 400));
      await _settle(tester);
      expect(find.text('6 files in its copy'), findsOneWidget);
      expect(find.text('Merge'), findsNothing);
      expect(find.text('Discard'), findsOneWidget);
    },
  );

  testWidgets('rows act through the bridge and open their pages', (
    tester,
  ) async {
    final bridge = DashboardBridge();
    await _open(tester, bridge);
    await tester.tap(find.text('11 more'));
    await _settle(tester);
    await _scrollTo(tester, find.text('Pause'));
    await tester.tap(find.text('Pause'));
    await _settle(tester);
    expect(bridge.pausedSchedules, ['backup']);
    await tester.tap(find.text('Fix'));
    await _settle(tester);
    expect(find.byType(SchedulesPage), findsOneWidget);
  });

  testWidgets('a bar opens its facts; Open chat closes on that chat', (
    tester,
  ) async {
    final bridge = DashboardBridge();
    final host = await _open(tester, bridge);
    expect(find.textContaining('desync'), findsOneWidget);
    expect(find.textContaining('3 running · 5 done'), findsOneWidget);
    expect(find.textContaining('Research VPS'), findsOneWidget);
    expect(find.textContaining('1 running · 5 done'), findsOneWidget);
    expect(
      find.text('4 running · 10 done · 1 stopped · 1 failed'),
      findsOneWidget,
    );
    expect(find.text('16:30 Evening paper digest'), findsOneWidget);
    expect(find.text(' · +2'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('bar:a-settings')));
    await _settle(tester);
    expect(find.text('Refactor settings rows'), findsWidgets);
    expect(find.text('Sisyphus · gpt-6.1'), findsOneWidget);
    expect(find.text('10:15–10:50 · 35m 00s'), findsOneWidget);
    expect(find.text('Rows now share one widget.'), findsWidgets);
    await tester.tap(find.text('Open chat'));
    await _settle(tester);
    expect(host.opened, (
      machineId: 'a',
      chatId: 4,
      title: 'Compaction follow-up',
    ));
  });

  testWidgets('a live bar stops from its sheet', (tester) async {
    final bridge = DashboardBridge();
    await _open(tester, bridge);
    await tester.tap(find.byKey(const ValueKey('bar:b-baseline')));
    await _settle(tester);
    expect(find.text('Training epoch 4'), findsWidgets);
    await tester.tap(find.text('Stop').last);
    await _settle(tester);
    expect(bridge.stoppedRuns, ['b-baseline']);
  });

  testWidgets(
    'Running stops a run and keeps it on refusal; Done groups by project',
    (tester) async {
      final bridge = _Bridge()..failStop = true;
      await _open(tester, bridge);
      await _scrollTo(tester, find.text('Running'));
      expect(find.text('Rerun the baseline'), findsOneWidget);
      expect(find.text('Scoring batch 3 of 5'), findsOneWidget);
      expect(find.byType(BotCluster), findsWidgets, reason: 'a group chat');
      await tester.tap(find.text('Stop').first);
      await _settle(tester);
      const message = "Couldn't stop the run. Try again.";
      expect(find.text(message), findsOneWidget);
      expect(find.text('Private stop detail'), findsNothing);
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/dashboard_stop_failure.png'),
      );
      expect(find.text('Rerun the baseline'), findsOneWidget);
      expect(bridge.stoppedRuns, ['b-baseline']);

      bridge.failStop = false;
      await tester.tap(find.text('Stop').first);
      await _settle(tester);
      expect(find.text(message), findsNothing);
      expect(bridge.stoppedRuns, ['b-baseline', 'b-baseline']);
      await _scrollTo(tester, find.text('Research lab · 5 done'));
      expect(find.text('Kanto · 5 done · 1 stopped'), findsOneWidget);
      expect(find.text('Stopped after 54m 00s'), findsOneWidget);
      expect(
        find.byKey(const ValueKey('done:b-fetch')),
        findsNothing,
        reason: 'failures are in Needs',
      );
    },
  );

  testWidgets('earlier days step back and Now returns', (tester) async {
    final bridge = DashboardBridge();
    await _open(tester, bridge);
    final yesterday = at(0, 0) - 86400;
    await tester.tap(find.bySemanticsLabel('Earlier day'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 400));
    await _settle(tester);
    expect(bridge.runQueries.any((query) => query.from == yesterday), isTrue);
    expect(find.text('Yesterday'), findsWidgets);
    expect(find.text('Nothing finished yesterday.'), findsOneWidget);
    expect(find.text('Running'), findsNothing);
    await tester.tap(find.text('Now'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 400));
    await _settle(tester);
    expect(find.text('Today'), findsOneWidget);
    expect(find.text('Now'), findsNothing);
  });

  testWidgets('today and earlier history retry without replacing known rows', (
    tester,
  ) async {
    const day = 86400;
    final today = at(0, 0);
    final yesterday = today - day;
    final bridge = _Bridge();
    await _open(tester, bridge);
    Finder bar(String id) => find.byKey(ValueKey('bar:$id'));
    expect(bar('a-settings'), findsOneWidget);

    bridge.machineRuns['a']!.add(
      run('new', 'New run', api.RunHistoryKind.chat, at(13, 0), at(13, 15)),
    );
    bridge.failHistoryOnce.add(('a', today));
    bridge.machineUpdates.add(
      const api.MachineUpdate.runChanged(
        runId: 'new',
        chatId: 1,
        status: 'done',
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 700));
    await tester.pump();
    expect(bar('a-settings'), findsOneWidget);
    expect(bar('new'), findsNothing);
    expect(find.textContaining('Private history detail'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    await _settle(tester);
    expect(bar('new'), findsOneWidget);
    expect(
      bridge.historyCalls.where((key) => key == ('a', today)),
      hasLength(3),
    );

    for (final id in ['a', 'b']) {
      bridge.machineRuns[id]!.add(
        run(
          'earlier-$id',
          'Earlier run',
          api.RunHistoryKind.chat,
          at(12, 0) - day,
          at(12, 30) - day,
        ),
      );
    }
    bridge.failHistoryOnce.add(('a', yesterday));
    await tester.tap(find.bySemanticsLabel('Earlier day'));
    await _settle(tester);
    await tester.pump();
    expect(bar('earlier-b'), findsOneWidget);
    expect(bar('earlier-a'), findsNothing);
    expect(find.textContaining('Private history detail'), findsNothing);
    expect(find.text('Nothing finished yesterday.'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    await _settle(tester);
    expect(bar('earlier-a'), findsOneWidget);
    expect(bar('earlier-b'), findsOneWidget);
    expect(
      bridge.historyCalls.where((key) => key == ('a', yesterday)),
      hasLength(2),
    );
  });

  testWidgets('back closes without a chat', (tester) async {
    final bridge = DashboardBridge();
    final host = await _open(tester, bridge);
    await tester.tap(find.bySemanticsLabel('Back from dashboard'));
    await _settle(tester);
    expect(host.closed, isTrue);
    expect(host.opened, isNull);
  });
}
