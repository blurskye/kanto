import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/composer/composer_sheet.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';

/// A host button that opens the sheet and records each speed the sheet picks.
Widget _host(FakeBridge bridge, List<String> picked) => Scaffold(
  body: Builder(
    builder: (context) => Center(
      child: TextButton(
        onPressed: () => showComposerSheet(
          context,
          bridge: bridge,
          machineId: 'm1',
          chatId: 3,
          onAttached: (_) {},
          speed: 'default',
          onSpeed: picked.add,
        ),
        child: const Text('open sheet'),
      ),
    ),
  ),
);

/// A chat on a model with the given speed variants.
FakeBridge _bridge(List<api.SpeedChoice> speeds) {
  final bridge = FakeBridge();
  bridge.agentChoices = const [
    api.AgentChoice(
      id: 'sisyphus',
      name: 'Sisyphus',
      isMainAgent: true,
      isSubagent: false,
      defaultEffort: 'default',
      defaultEffortLabel: 'Default',
    ),
  ];
  bridge.modelChoices = [
    api.ProviderModels(
      providerId: 'openai_codex',
      accountId: 'a1',
      accountLabel: 'openai_codex',
      ready: true,
      catalogRevision: 9,
      models: [
        api.ModelChoice(
          protocol: api.PhoneModelProtocol.openAiResponses,
          supportsForcedToolChoice: false,
          id: 'gpt-6.1-sol',
          label: 'GPT-6.1 Sol',
          efforts: const [api.EffortOption(key: 'default', label: 'Default')],
          notice: null,
          speedVariants: speeds,
        ),
      ],
    ),
  ];
  bridge.runtime = const api.ChatRuntime(
    agentId: 'sisyphus',
    providerId: 'openai_codex',
    modelId: 'gpt-6.1-sol',
    effort: 'default',
    access: api.AccessChoice.workspaceWrite,
  );
  return bridge;
}

void main() {
  testWidgets('a model with speed variants shows a Speed row that picks one', (
    tester,
  ) async {
    final picked = <String>[];
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.light),
        home: _host(
          _bridge(const [
            api.SpeedChoice(key: 'default', label: 'Default'),
            api.SpeedChoice(key: 'normal', label: 'Normal'),
            api.SpeedChoice(key: 'fast', label: 'Fast'),
          ]),
          picked,
        ),
      ),
    );
    await tester.tap(find.text('open sheet'));
    await tester.pumpAndSettle();

    expect(find.text('Speed'), findsOneWidget);
    await tester.tap(find.text('Speed'));
    await tester.pumpAndSettle();
    expect(find.text('Use model default'), findsOneWidget);
    await tester.tap(find.text('Fast'));
    await tester.pumpAndSettle();

    expect(picked, ['fast']);
  });

  testWidgets('a model with one speed variant has no Speed row', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(
        theme: kantoTheme(Brightness.light),
        home: _host(
          _bridge(const [api.SpeedChoice(key: 'default', label: 'Default')]),
          <String>[],
        ),
      ),
    );
    await tester.tap(find.text('open sheet'));
    await tester.pumpAndSettle();

    expect(find.text('Speed'), findsNothing);
  });
}
