import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/app.dart';
import 'package:kanto/src/chat/chat_screen.dart';
import 'package:kanto/src/dashboard/dashboard_screen.dart';
import 'package:kanto/src/pairing/pairing_screen.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/phone_preferences.dart';

import 'support/fake_bridge.dart';

void main() {
  testWidgets('startup quietly retries reads before opening pairing', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..failInitializations = 2
      ..failPairedReads = 1;
    await tester.pumpWidget(KantoApp(bridge: bridge));
    await tester.pump();
    expect(find.textContaining('startup read detail'), findsNothing);
    expect(find.byType(PairingScreen), findsNothing);

    await tester.pump(const Duration(milliseconds: 500));
    await tester.pump();
    expect(find.textContaining('paired read detail'), findsNothing);
    expect(find.byType(PairingScreen), findsNothing);
    expect(bridge.pairedReads, 1);

    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(find.byType(PairingScreen), findsOneWidget);
    expect(bridge.pairedReads, 2);
  });

  testWidgets('Pair keeps the ticket and clears its plain failure on retry', (
    tester,
  ) async {
    const machine = api.MachineSummary(
      id: 'm1',
      label: 'Laptop',
      isDefault: true,
    );
    final bridge = FakeBridge()
      ..failPairs = 1
      ..pairResult = machine;
    api.MachineSummary? paired;
    await tester.pumpWidget(
      MaterialApp(
        home: PairingScreen(
          bridge: bridge,
          onPaired: (machine) => paired = machine,
        ),
      ),
    );
    await tester.enterText(find.byType(TextField), 'saved-ticket');
    await tester.pump();
    await tester.tap(find.text('Pair'));
    await tester.pumpAndSettle();
    expect(find.text("Couldn't connect to that machine."), findsOneWidget);
    expect(find.textContaining('private pairing detail'), findsNothing);
    expect(find.text('saved-ticket'), findsOneWidget);
    expect(bridge.pairTickets, ['saved-ticket']);

    await tester.tap(find.text('Pair'));
    await tester.pumpAndSettle();
    expect(find.text("Couldn't connect to that machine."), findsNothing);
    expect(paired, machine);
    expect(bridge.pairTickets, ['saved-ticket', 'saved-ticket']);
  });

  testWidgets('the saved theme and text scale reach the whole app', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..devicePreferencesValue = phonePreferences(
        theme: api.PhoneTheme.dark,
        scale: 125,
      );
    await tester.pumpWidget(KantoApp(bridge: bridge));
    await tester.pumpAndSettle();

    expect(
      tester.widget<MaterialApp>(find.byType(MaterialApp)).themeMode,
      ThemeMode.dark,
    );
    final context = tester.element(find.byType(Scaffold).first);
    expect(MediaQuery.textScalerOf(context).scale(10), 12.5);
  });

  testWidgets('each saved destination opens its route at the next startup', (
    tester,
  ) async {
    for (final destination in api.PhoneStartupDestination.values) {
      final bridge = _StartupBridge();
      await bridge.saveDevicePreferences(
        phonePreferences().copyWith(
          startupDestination: destination,
          lastChats: const [api.RememberedChat(machineId: 'a', chatId: 1)],
        ),
      );
      await tester.pumpWidget(KantoApp(bridge: bridge));
      await tester.pumpAndSettle();
      switch (destination) {
        case api.PhoneStartupDestination.lastChat:
          expect(tester.widget<ChatScreen>(find.byType(ChatScreen)).chatId, 1);
          expect(bridge.creates, isEmpty);
        case api.PhoneStartupDestination.newChat:
          expect(tester.widget<ChatScreen>(find.byType(ChatScreen)).chatId, 3);
          expect(bridge.creates, ['a']);
        case api.PhoneStartupDestination.dashboard:
          expect(find.byType(DashboardScreen), findsOneWidget);
          expect(bridge.creates, isEmpty);
      }
      expect(bridge.sends, isEmpty);
      await tester.pumpWidget(const SizedBox.shrink());
      await tester.pumpAndSettle();
    }
  });

  testWidgets(
    'an inaccessible remembered chat leaves other machines and drafts alone',
    (tester) async {
      final bridge = _StartupBridge()..draftText = 'Keep my draft';
      await bridge.saveDevicePreferences(
        phonePreferences().copyWith(
          lastChats: const [
            api.RememberedChat(machineId: 'a', chatId: 99),
            api.RememberedChat(machineId: 'b', chatId: 4),
          ],
        ),
      );
      await tester.pumpWidget(KantoApp(bridge: bridge));
      await tester.pumpAndSettle();
      final chat = tester.widget<ChatScreen>(find.byType(ChatScreen));
      expect((chat.machineId, chat.chatId), ('a', 2));
      expect(find.text('Keep my draft'), findsOneWidget);
      expect(bridge.saves, isEmpty);
      expect(bridge.sends, isEmpty);
      expect(
        bridge.devicePreferencesValue.lastChats,
        contains(const api.RememberedChat(machineId: 'b', chatId: 4)),
      );
    },
  );
}

class _StartupBridge extends FakeBridge {
  _StartupBridge()
    : super(
        machines: const [
          api.MachineSummary(id: 'a', label: 'A', isDefault: true),
          api.MachineSummary(id: 'b', label: 'B', isDefault: false),
        ],
        groups: const [
          api.ProjectGroup(
            title: 'Chats',
            chats: [
              api.ChatSummary(id: 1, title: 'Remembered', botIds: []),
              api.ChatSummary(id: 2, title: 'Newest', botIds: []),
            ],
          ),
        ],
      );

  final List<String> creates = [];

  @override
  Future<int> createChat(String machineId, int? projectId) async {
    creates.add(machineId);
    return 3;
  }
}
