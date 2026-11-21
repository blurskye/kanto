import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/composer/advanced_model_settings_page.dart';
import 'package:kanto/src/rust/api.dart' as api;

import 'support/fake_bridge.dart';

api.ModelSettingsValues _values({String temperature = ''}) =>
    api.ModelSettingsValues(
      maxOutputTokens: '',
      temperature: temperature,
      topP: '',
      presencePenalty: '',
      frequencyPenalty: '',
      stops: '',
      format: 'default',
      schemaName: '',
      schema: '',
    );

/// A model that accepts an output limit and a temperature, and nothing else.
api.ModelSettingsPage _page({required int? chatId}) => api.ModelSettingsPage(
  target: api.ModelSettingsTarget(
    providerId: 'openai',
    accountId: 'a1',
    modelId: 'gpt-5',
    chatId: chatId,
    catalogRevision: 9,
  ),
  revision: 7,
  hasChatOverride: false,
  modelDefault: _values(temperature: '1'),
  effective: _values(temperature: '0.7'),
  capabilities: api.ModelSettingsCapabilities(
    maxOutputTokens: 4096,
    temperature: const api.ModelSettingsLimit(min: 0, max: 2, defaultHint: '1'),
    verbosity: const [],
    text: false,
    json: false,
    jsonSchema: false,
  ),
);

Future<void> _pump(
  WidgetTester tester,
  FakeBridge bridge, {
  int chatId = 3,
}) async {
  tester.view.physicalSize = const Size(390, 844);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: SingleChildScrollView(
          child: AdvancedModelSettingsPage(
            bridge: bridge,
            machineId: 'm1',
            model: const api.PhoneModelSelection_Direct(
              providerId: 'openai',
              accountId: 'a1',
              modelId: 'gpt-5',
              protocol: api.PhoneModelProtocol.openAiResponses,
            ),
            chatId: chatId > 0 ? chatId : null,
            onBack: () {},
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

class _FlakySettings extends FakeBridge {
  int reads = 0;
  int saveAttempts = 0;

  @override
  Future<api.ModelSettingsPage> loadModelSettings(
    String machineId,
    api.PhoneModelSelection_Direct model,
    int? chatId,
  ) async {
    if (++reads == 1) throw StateError('Private settings detail');
    return super.loadModelSettings(machineId, model, chatId);
  }

  @override
  Future<void> saveModelSettings(
    String machineId,
    api.ModelSettingsSave request,
  ) {
    saveAttempts++;
    return super.saveModelSettings(machineId, request);
  }
}

class AccountDefaultsFixture extends FakeBridge {
  AccountDefaultsFixture() {
    modelSettingsPage = _page(chatId: 3);
  }

  final reply = Completer<void>();
  final reads = <Map<String, dynamic>>[];
  final writes = <Map<String, dynamic>>[];
  final defaults = <String, dynamic>{
    'thinking_enabled': false, 'temperature': 0, 'stop': <String>[],
  };

  @override
  Future<String> phoneLoadAccountModelSettings(String machine, String target) async {
    reads.add(jsonDecode(target) as Map<String, dynamic>);
    return jsonEncode({'target': reads.last, 'revision': 12, 'settings': defaults});
  }

  @override
  Future<String> phoneSaveAccountModelSettings(String machine, String request) async {
    writes.add(jsonDecode(request) as Map<String, dynamic>);
    await reply.future;
    return jsonEncode({
      'target': writes.last['target'], 'revision': 13, 'settings': writes.last['settings'],
    });
  }

  @override
  Future<String> phoneLoadModelSettingsInheritance(String machine, String target) async =>
      jsonEncode({'revision': 7, 'inheritance': {
        'model_has_override': true, 'effective_model_default': {'temperature': 1},
      }});
}

void main() {
  for (final succeeds in [true, false]) {
    testWidgets('edits only the selected account defaults ($succeeds)', (tester) async {
      final bridge = AccountDefaultsFixture();
      await _pump(tester, bridge);
      expect(bridge.reads.single, {
        'provider_id': 'openai', 'account_id': 'a1', 'catalog_revision': 9,
      });
      await tester.tap(find.text('Account default'));
      await tester.pumpAndSettle();
      final field = find.byKey(const ValueKey('model-setting-0'));
      expect(tester.widget<TextField>(field).readOnly, isFalse);
      await tester.enterText(field, '2048');
      await tester.pump();
      await tester.tap(find.text('Save'));
      await tester.pump();
      expect(tester.widget<TextField>(field).readOnly, isTrue);
      expect(tester.widget<InkWell>(find.ancestor(
        of: find.text('Saving…'), matching: find.byType(InkWell),
      )).onTap, isNull);
      expect(bridge.modelSettingsSaves, isEmpty);
      expect(bridge.writes.single, {
        'target': bridge.reads.single, 'expected_revision': 12,
        'settings': {
          'thinking_enabled': false, 'temperature': 0, 'stop': [],
          'max_output_tokens': 2048,
        },
      });
      if (succeeds) {
        bridge.reply.complete();
      } else {
        bridge.reply.completeError(StateError('private detail'));
      }
      await tester.pumpAndSettle();
      expect(find.text("Couldn't save. Try again."),
          succeeds ? findsNothing : findsOneWidget);
      expect(find.text('2048'), findsOneWidget);
      expect(find.textContaining('private detail'), findsNothing);
    });
  }

  testWidgets('the model can be set to inherit from its account', (tester) async {
    final bridge = AccountDefaultsFixture();
    await _pump(tester, bridge);
    await tester.tap(find.text('Model default'));
    await tester.pumpAndSettle();
    expect(find.text('Use account default'), findsOneWidget);
    await tester.tap(find.byType(Switch));
    await tester.pump();
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.modelSettingsSaves.single.scopeModelDefault, isTrue);
    expect(bridge.modelSettingsSaves.single.inherit, isTrue);
    expect(bridge.writes, isEmpty);
  });

  testWidgets('a settings read retries quietly and shows the form', (
    tester,
  ) async {
    final bridge = _FlakySettings()..modelSettingsPage = _page(chatId: 3);
    await _pump(tester, bridge);
    expect(bridge.reads, 1);
    expect(find.byType(Text), findsOneWidget); // Back is the only text.
    expect(find.textContaining('Private settings detail'), findsNothing);

    await tester.pump(const Duration(milliseconds: 500));
    expect(bridge.reads, 2);
    expect(find.text('Apply to'), findsOneWidget);
    expect(find.text('0.7'), findsOneWidget);
  });
  testWidgets('edits this chat temperature and saves it', (tester) async {
    final bridge = FakeBridge()..modelSettingsPage = _page(chatId: 3);
    await _pump(tester, bridge);
    expect(find.text('Apply to'), findsOneWidget);

    // The chat follows the model default at first, so its fields are locked.
    await tester.tap(find.byType(Switch));
    await tester.pump();
    await tester.enterText(
      find.byKey(const ValueKey('model-setting-1')),
      '0.5',
    );
    await tester.pump();
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();

    expect(bridge.modelSettingsSaves, hasLength(1));
    final save = bridge.modelSettingsSaves.single;
    expect(save.scopeModelDefault, isFalse);
    expect(save.inherit, isFalse);
    expect(save.revision, 7);
    expect(save.values.temperature, '0.5');
  });

  testWidgets(
    'says a new chat needs a message before it has its own settings',
    (tester) async {
      final bridge = FakeBridge()..modelSettingsPage = _page(chatId: null);
      await _pump(tester, bridge, chatId: 0);
      expect(
        find.text('Send a message first to customize this chat.'),
        findsOneWidget,
      );
      final thisChat = tester.widget<InkWell>(
        find.ancestor(
          of: find.text('This chat'),
          matching: find.byType(InkWell),
        ),
      );
      expect(thisChat.onTap, isNull);
    },
  );

  testWidgets('a refused save keeps the form filled and ready to retry', (
    tester,
  ) async {
    final bridge = _FlakySettings()
      ..modelSettingsPage = _page(chatId: 3)
      ..modelSettingsSaveError = 'Temperature is above the model maximum.';
    await _pump(tester, bridge);
    await tester.pump(const Duration(milliseconds: 500));
    await tester.tap(find.byType(Switch));
    await tester.pump();
    await tester.enterText(
      find.byKey(const ValueKey('model-setting-0')),
      '2048',
    );
    final temperature = find.byKey(const ValueKey('model-setting-1'));
    await tester.enterText(temperature, '0.5');
    await tester.pump();
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();

    expect(bridge.saveAttempts, 1);
    expect(bridge.modelSettingsSaves, isEmpty);
    expect(
      find.text("Couldn't save the model settings. Try again."),
      findsOneWidget,
    );
    expect(
      find.textContaining('Temperature is above the model maximum.'),
      findsNothing,
    );
    expect(find.text('2048'), findsOneWidget);
    expect(find.text('0.5'), findsOneWidget);

    await tester.enterText(temperature, '0.6');
    await tester.pump();
    expect(
      find.text("Couldn't save the model settings. Try again."),
      findsNothing,
    );
    bridge.modelSettingsSaveError = null;
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(bridge.saveAttempts, 2);
    final save = bridge.modelSettingsSaves.single;
    expect(save.inherit, isFalse);
    expect(save.values.maxOutputTokens, '2048');
    expect(save.values.temperature, '0.6');
  });
}
