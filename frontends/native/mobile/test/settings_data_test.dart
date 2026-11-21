import 'package:flutter/material.dart';
import 'package:kanto/src/settings/phone_settings_dropdown.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/media_voice_page.dart';
import 'package:kanto/src/settings/model_overrides_page.dart';
import 'package:kanto/src/settings/phone_preferences.dart';
import 'package:kanto/src/settings/phone_settings_detail.dart';
import 'package:kanto/src/settings/provider_accounts_page.dart';
import 'package:kanto/src/settings/quota_usage_page.dart';
import 'package:kanto/src/settings/saved_memories_page.dart';
import 'package:kanto/src/settings/usage_chart.dart';

import 'support/fake_bridge.dart';

const machines = [
  api.MachineSummary(id: 'one', label: 'One', isDefault: true),
  api.MachineSummary(id: 'two', label: 'Two', isDefault: false),
];
const groups = [
  api.ProjectGroup(
    projectId: 3,
    title: 'Project',
    chats: [
      api.ChatSummary(id: 7, title: 'First chat', botIds: []),
      api.ChatSummary(id: 9, title: 'Second chat', botIds: []),
    ],
  ),
];

api.SavedMemoryRow memory(
  String id,
  String title, {
  String kind = 'Preference',
  String scope = 'This chat',
}) => api.SavedMemoryRow(
  id: id,
  version: BigInt.from(4),
  pinned: true,
  when: 'When answering',
  title: title,
  folder: 'notes',
  kind: kind,
  scope: scope,
  content: 'Keep the original text.\n雪',
  sources: ['Chat 7 · User request'],
  updatedAt: '2026-11-03',
);

Future<void> pump(WidgetTester tester, Widget page) async {
  tester.view.physicalSize = const Size(390, 844);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(MaterialApp(home: page));
  await tester.pumpAndSettle();
}

class MachineBridge extends FakeBridge {
  MachineBridge() : super(machines: machines);
  final mediaLoads = <String>[];
  final accountLoads = <String>[];

  @override
  Future<api.MediaPreferences> loadMediaPreferences(String machineId) {
    mediaLoads.add(machineId);
    return super.loadMediaPreferences(machineId);
  }

  @override
  Future<api.AccountsPage> providerAccountsPage(String machineId) {
    accountLoads.add(machineId);
    return super.providerAccountsPage(machineId);
  }
}

class _UnavailableUsage extends FakeBridge {
  @override
  Future<api.UsageSummary> usageSummary({
    required String machineId,
    required int days,
    String? providerId,
    String search = '',
  }) async => throw StateError('Private usage detail');
}

class _ModelReadBridge extends FakeBridge {
  bool rejectReads = false;
  int configurationReads = 0;
  int catalogReads = 0;

  @override
  Future<String> editorSettings(String machineId) async {
    configurationReads++;
    if (rejectReads) throw StateError('private model settings');
    return super.editorSettings(machineId);
  }

  @override
  Future<List<api.ProviderModels>> modelMenu(String machineId) async {
    catalogReads++;
    if (rejectReads) throw StateError('private catalog');
    return super.modelMenu(machineId);
  }
}

void main() {
  testWidgets('model settings and catalogs survive missed reads', (
    tester,
  ) async {
    final bridge = _ModelReadBridge()
      ..modelChoices = const [
        api.ProviderModels(
          providerId: 'provider',
          accountId: 'account',
          accountLabel: 'provider',
          ready: true,
          models: [
            api.ModelChoice(
              protocol: api.PhoneModelProtocol.openAiResponses,
              supportsForcedToolChoice: false,
              id: 'm',
              label: 'A model',
              efforts: [],
              speedVariants: [],
            ),
          ],
        ),
      ];
    await pump(tester, ModelOverridesPage(bridge: bridge, machineId: 'one'));
    bridge.rejectReads = true;
    await tester
        .widget<PhoneSettingsDetail>(find.byType(PhoneSettingsDetail))
        .onRefresh!();
    await tester.pump();
    expect(find.text('A model'), findsOneWidget);
    expect(find.text('Codemode only'), findsOneWidget);
    expect(find.textContaining('private'), findsNothing);
    expect(find.text('No models found.'), findsNothing);
    bridge
      ..rejectReads = false
      ..modelChoices = [];
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(bridge.configurationReads, 3);
    expect(bridge.catalogReads, 3);
    expect(find.text('No models found.'), findsOneWidget);
  });

  testWidgets(
    'a rejected Codemode change keeps the choice and shows one toast',
    (tester) async {
      final bridge = _ModelReadBridge()..editorSaveFails = true;
      await pump(tester, ModelOverridesPage(bridge: bridge, machineId: 'one'));
      await tester.tap(find.text('All models'));
      await tester.pumpAndSettle();
      final choice = find.byType(DropdownButtonFormField<String>).last;
      await tester.tap(choice);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Off').last);
      await tester.pumpAndSettle();
      expect(
        tester.widget<DropdownButtonFormField<String>>(choice).initialValue,
        'off',
      );
      expect(
        find.text("Couldn't save the codemode setting. Try again."),
        findsOneWidget,
      );
      expect(find.byType(PhoneSettingsToast), findsOneWidget);
      expect(find.textContaining('Settings changed elsewhere'), findsNothing);
      expect(bridge.editorSaves, isEmpty);
      bridge
        ..editorSaveFails = false
        ..rejectReads = true;
      await tester.tap(choice);
      await tester.pumpAndSettle();
      await tester.tap(find.text('On').last);
      await tester.pumpAndSettle();
      expect(bridge.editorSaves.single, contains('"codemode":"on"'));
      expect(find.byType(PhoneSettingsToast), findsNothing);
      expect(find.text('Codemode on'), findsOneWidget);
    },
  );

  testWidgets(
    'saved memories use the chosen chat, paginate and show exact content and sources',
    (tester) async {
      final bridge = FakeBridge(groups: groups)
        ..memoriesPage = api.SavedMemoriesPage(
          records: [memory('a', 'Short answers')],
          more: true,
        );
      await pump(tester, SavedMemoriesPage(bridge: bridge, machineId: 'one'));
      expect(bridge.memoryQueries.single, (
        machineId: 'one',
        chatId: 7,
        query: '',
        after: null,
      ));
      expect(find.text('This chat'), findsOneWidget);
      await tester.tap(find.text('Short answers'));
      await tester.pumpAndSettle();
      expect(find.text('This chat'), findsNWidgets(2));
      expect(find.text('Keep the original text.\n雪'), findsOneWidget);
      expect(find.text('Chat 7 · User request'), findsOneWidget);
      await tester.tap(find.byTooltip('Close'));
      await tester.pumpAndSettle();
      bridge.memoriesPage = api.SavedMemoriesPage(
        records: [
          memory('b', 'Use Dart', scope: 'This project'),
          memory('c', 'Other', kind: 'private kind', scope: 'private scope'),
        ],
        more: false,
      );
      bridge.failMemories = true;
      await tester.tap(find.text('More memories'));
      await tester.pumpAndSettle();
      expect(find.text('Short answers'), findsOneWidget);
      expect(find.text('Use Dart'), findsNothing);
      bridge.failMemories = false;
      await tester.pump(const Duration(seconds: 1));
      await tester.pumpAndSettle();
      expect(bridge.memoryQueries.map((request) => request.after), [
        null,
        'a',
        'a',
      ]);
      expect(find.text('Short answers'), findsOneWidget);
      expect(find.text('Use Dart'), findsOneWidget);
      expect(find.text('This project'), findsOneWidget);
      expect(find.textContaining('private'), findsNothing);
      await tester.enterText(find.byType(TextField), 'language');
      await tester.testTextInput.receiveAction(TextInputAction.search);
      await tester.pumpAndSettle();
      expect(bridge.memoryQueries.last.query, 'language');
      expect(bridge.memoryQueries.last.after, isNull);
      expect(find.text('Short answers'), findsNothing);
      await tester.tap(find.byType(PhoneSettingsDropdown<int>));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Second chat').last);
      await tester.pumpAndSettle();
      expect(bridge.memoryQueries.last.chatId, 9);
      expect(bridge.memoryQueries.last.after, isNull);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets('memory edits keep the original version and metadata', (
    tester,
  ) async {
    final record = memory('a', 'Short answers');
    final bridge = FakeBridge(groups: groups)
      ..memoriesPage = api.SavedMemoriesPage(records: [record], more: false);
    await pump(tester, SavedMemoriesPage(bridge: bridge, machineId: 'one'));
    await tester.tap(find.text('Short answers'));
    await tester.pumpAndSettle();
    await tester.enterText(
      find.widgetWithText(TextField, 'Title'),
      'New title',
    );
    await tester.enterText(
      find.widgetWithText(TextField, 'Memory'),
      'New content 雪',
    );
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    final change = bridge.savedMemoryChanges.single;
    expect(change.machineId, 'one');
    expect(change.chatId, 7);
    expect(change.record, record);
    expect(change.record.version, BigInt.from(4));
    expect(change.record.pinned, isTrue);
    expect(change.record.when, 'When answering');
    expect(change.title, 'New title');
    expect(change.content, 'New content 雪');
    expect(change.delete, isFalse);
    expect(bridge.memoryQueries, hasLength(2));
    expect(find.byTooltip('Close'), findsNothing);
  });

  testWidgets(
    'failed memory save keeps edits and requires discard before closing',
    (tester) async {
      final bridge = FakeBridge(groups: groups)
        ..memoriesPage = api.SavedMemoriesPage(
          records: [memory('a', 'Short answers')],
          more: false,
        )
        ..savedMemoryError = 'This memory changed.';
      await pump(tester, SavedMemoriesPage(bridge: bridge, machineId: 'one'));
      await tester.tap(find.text('Short answers'));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.widgetWithText(TextField, 'Title'),
        'My draft',
      );
      await tester.pumpAndSettle();
      await tester.ensureVisible(find.text('Save'));
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(bridge.savedMemoryChanges, hasLength(1));
      expect(find.text('My draft'), findsOneWidget);
      expect(
        find.text("Couldn't save. Try again."),
        findsOneWidget,
      );
      expect(find.textContaining('This memory changed.'), findsNothing);
      await tester.tap(find.byTooltip('Close'));
      await tester.pumpAndSettle();
      expect(find.text('Discard changes?'), findsOneWidget);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(find.text('My draft'), findsOneWidget);
      await tester.ensureVisible(find.text('Discard'));
      await tester.tap(find.text('Discard'));
      await tester.pumpAndSettle();
      expect(find.text('My draft'), findsNothing);
      expect(find.widgetWithText(TextField, 'Short answers'), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'memory deletion needs confirmation and retains the expected version',
    (tester) async {
      final record = memory('a', 'Short answers');
      final bridge = FakeBridge(groups: groups)
        ..memoriesPage = api.SavedMemoriesPage(records: [record], more: false);
      await pump(tester, SavedMemoriesPage(bridge: bridge, machineId: 'one'));
      await tester.tap(find.text('Short answers'));
      await tester.pumpAndSettle();
      await tester.ensureVisible(find.text('Delete'));
      await tester.tap(find.text('Delete'));
      await tester.pumpAndSettle();
      expect(bridge.savedMemoryChanges, isEmpty);
      expect(find.text('Past chats are not changed.'), findsOneWidget);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Delete'));
      await tester.pumpAndSettle();
      bridge.savedMemoryError = 'private delete marker';
      await tester.tap(find.text('Delete').last);
      await tester.pumpAndSettle();
      expect(bridge.savedMemoryChanges.single.delete, isTrue);
      expect(bridge.savedMemoryChanges.single.record, record);
      expect(
        find.text("Couldn't save. Try again."),
        findsOneWidget,
      );
      expect(find.textContaining('private delete marker'), findsNothing);
      expect(find.text(record.content), findsOneWidget);
      expect(bridge.memoryQueries, hasLength(1));

      bridge.savedMemoryError = null;
      await tester.tap(find.text('Delete'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Delete').last);
      await tester.pumpAndSettle();
      expect(bridge.savedMemoryChanges, hasLength(2));
      expect(bridge.savedMemoryChanges.last.record, record);
      expect(bridge.memoryQueries, hasLength(2));
    },
  );

  testWidgets(
    'a failed memory search keeps the previous records and search text',
    (tester) async {
      final bridge = FakeBridge(groups: groups)
        ..memoriesPage = api.SavedMemoriesPage(
          records: [memory('a', 'Keep me')],
          more: false,
        );
      await pump(tester, SavedMemoriesPage(bridge: bridge, machineId: 'one'));
      bridge.failMemories = true;
      await tester.enterText(find.byType(TextField), 'Draft query');
      await tester.testTextInput.receiveAction(TextInputAction.search);
      await tester.pumpAndSettle();
      expect(find.text('Keep me'), findsOneWidget);
      expect(find.text('Draft query'), findsOneWidget);
      expect(find.textContaining('Could not load memories.'), findsNothing);
      expect(find.text('Retry'), findsNothing);
      bridge
        ..failMemories = false
        ..memoriesPage = api.SavedMemoriesPage(
          records: [memory('b', 'Found it')],
          more: false,
        );
      await tester.pump(const Duration(seconds: 1));
      await tester.pumpAndSettle();
      expect(bridge.memoryQueries.map((request) => request.query), [
        '',
        'Draft query',
        'Draft query',
      ]);
      expect(find.text('Keep me'), findsNothing);
      expect(find.text('Found it'), findsOneWidget);
    },
  );

  testWidgets('automatic memory lookup stays quiet when it fails', (
    tester,
  ) async {
    final bridge = FakeBridge(groups: groups)..failMemories = true;
    await pump(tester, SavedMemoriesPage(bridge: bridge, machineId: 'one'));
    expect(find.text('Retry'), findsNothing);
    expect(find.text("Couldn't search the memories. Try again."), findsNothing);
    expect(find.text('Nothing saved yet.'), findsNothing);
  });

  testWidgets('an automatic usage read failure leaves the page quiet', (
    tester,
  ) async {
    await pump(
      tester,
      QuotaUsagePage(bridge: _UnavailableUsage(), machineId: 'one'),
    );
    expect(find.text('Filters'), findsOneWidget);
    expect(find.text('Retry'), findsNothing);
    expect(find.byType(UsageChart), findsNothing);
    expect(tester.takeException(), isNull);
  });

  testWidgets(
    'usage filters reach the backend, reset and stay scoped to a machine',
    (tester) async {
      final bridge = FakeBridge(machines: machines)
        ..usageSummaryValue = const api.UsageSummary(
          requests: 4,
          succeeded: 4,
          failed: 0,
          inputTokens: 100,
          outputTokens: 50,
          costs: ['USD 0.42'],
          truncated: true,
          providers: [
            api.UsageProviderTotal(
              id: 'openai',
              label: 'OpenAI',
              requests: 4,
              tokens: 150,
              costs: [api.UsageCost(currency: 'USD', millionths: 420000)],
            ),
          ],
          buckets: [
            api.UsageBucket(
              startsAt: 1793650000,
              inputTokens: 100,
              outputTokens: 50,
              costs: [api.UsageCost(currency: 'USD', millionths: 420000)],
            ),
          ],
        );
      await pump(tester, QuotaUsagePage(bridge: bridge, machineId: 'one'));
      expect(find.byType(UsageChart), findsOneWidget);
      expect(find.textContaining('This report is partial.'), findsNothing);
      expect(find.text('4 requests'), findsOneWidget);
      await tester.tap(find.text('Tokens'));
      await tester.pumpAndSettle();
      expect(tester.widget<UsageChart>(find.byType(UsageChart)).tokens, isTrue);
      await tester.tap(find.text('Filters'));
      await tester.pumpAndSettle();
      await tester.tap(find.byType(PhoneSettingsDropdown<String>).last);
      await tester.pumpAndSettle();
      await tester.tap(find.text('OpenAI').last);
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), 'gpt');
      await tester.tap(find.text('Apply'));
      await tester.pumpAndSettle();
      expect(bridge.usageQueries.last.providerId, 'openai');
      expect(bridge.usageQueries.last.search, 'gpt');
      await tester.tap(find.byTooltip('Reset filters'));
      await tester.pumpAndSettle();
      expect(bridge.usageQueries.last.providerId, isNull);
      expect(bridge.usageQueries.last.search, isEmpty);
      await tester.tap(find.byType(DropdownButtonFormField<String>).first);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Two').last);
      await tester.pumpAndSettle();
      expect(bridge.usageQueries.last.machineId, 'two');
      expect(tester.takeException(), isNull);
    },
  );

  test(
    'chart leaves missing measurements as gaps and never adds currencies',
    () {
      const missing = api.UsageBucket(startsAt: 0, inputTokens: 12, costs: []);
      const reported = api.UsageBucket(
        startsAt: 1,
        inputTokens: 12,
        outputTokens: 3,
        costs: [
          api.UsageCost(currency: 'USD', millionths: 2000000),
          api.UsageCost(currency: 'EUR', millionths: 4000000),
        ],
      );
      const tokens = UsageChart(buckets: [], tokens: true);
      const dollars = UsageChart(buckets: [], tokens: false, currency: 'USD');
      expect(tokens.value(missing), isNull);
      expect(tokens.value(reported), 15);
      expect(dollars.value(missing), isNull);
      expect(dollars.value(reported), 2);
    },
  );

  testWidgets('provider picker reloads accounts for the selected machine', (
    tester,
  ) async {
    final bridge = MachineBridge();
    await pump(tester, ProviderAccountsPage(bridge: bridge, machineId: 'one'));
    await tester.tap(find.byType(DropdownButtonFormField<String>));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Two').last);
    await tester.pumpAndSettle();
    expect(bridge.accountLoads, ['one', 'two']);
    expect(tester.takeException(), isNull);
  });

  testWidgets(
    'media picker reloads preferences and cannot discard an unsaved edit',
    (tester) async {
      final bridge = MachineBridge();
      await pump(tester, MediaVoicePage(bridge: bridge, machineId: 'one'));
      await tester.tap(find.byType(DropdownButtonFormField<String>).first);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Two').last);
      await tester.pumpAndSettle();
      expect(bridge.mediaLoads, ['one', 'two']);
      await tester.dragUntilVisible(
        find.text('Send media to the provider'),
        find.byType(ListView),
        const Offset(0, -150),
      );
      await tester.ensureVisible(find.text('Send media to the provider'));
      await tester.tap(find.byType(Switch).first);
      await tester.pumpAndSettle();
      expect(
        tester
            .widget<DropdownButtonFormField<String>>(
              find.byType(DropdownButtonFormField<String>).first,
            )
            .onChanged,
        isNull,
      );
      expect(tester.takeException(), isNull);
    },
  );
}
