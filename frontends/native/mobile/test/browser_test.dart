import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/theme.dart';
import 'package:kanto/src/workspace/tool_style.dart';
import 'package:kanto/src/workspace/workspace_panel.dart';

import 'support/fake_bridge.dart';

class BrowserBridge extends FakeBridge {
  final updates = <String, StreamController<api.PhoneBrowserUpdate>>{};
  final inputs = <(String, api.PhoneBrowserAction, String)>[];
  final controls = <(String, bool)>[];
  final grants = <(String, String)>[];
  int watches = 0;
  bool refuseText = false;
  bool refuseActions = false;
  Completer<api.PhoneBrowserView>? pendingInput;
  api.PhoneBrowserView view = api.PhoneBrowserView(
    session: BigInt.one,
    url: 'https://example.com',
    title: 'Example',
    tabs: const [],
    lease: Uint8List(16),
    agentGrant: 'none',
    running: true,
    heldElsewhere: false,
  );

  @override
  Stream<api.PhoneBrowserUpdate> phoneWatchBrowser(
    String machineId, {
    String profile = 'default',
  }) {
    watches++;
    return updates
        .putIfAbsent(
          profile,
          () => StreamController<api.PhoneBrowserUpdate>.broadcast(),
        )
        .stream;
  }

  @override
  Future<api.PhoneBrowserView> phoneBrowserControl(
    String machineId,
    bool take,
    List<int> lease, {
    String profile = 'default',
  }) async {
    controls.add((profile, take));
    if (refuseActions && take) throw StateError('RAW BROWSER ACTION');
    return view;
  }

  @override
  Future<api.PhoneBrowserView> phoneBrowserInput(
    String machineId,
    List<int> lease,
    api.PhoneBrowserAction action, {
    String profile = 'default',
    String text = '',
    double x = 0,
    double y = 0,
  }) async {
    inputs.add((profile, action, text));
    if (action == api.PhoneBrowserAction.type && refuseText) {
      throw StateError('Text refused.');
    }
    if (refuseActions) throw StateError('RAW BROWSER ACTION');
    if (pendingInput != null) return pendingInput!.future;
    return view;
  }

  @override
  Future<api.PhoneBrowserView> phoneBrowserGrant(
    String machineId,
    String profile,
    String grant,
  ) async {
    grants.add((profile, grant));
    if (refuseActions) throw StateError('RAW BROWSER ACTION');
    view = api.PhoneBrowserView(
      session: BigInt.one,
      url: view.url,
      title: view.title,
      tabs: view.tabs,
      lease: view.lease,
      agentGrant: grant,
      running: view.running,
      heldElsewhere: view.heldElsewhere,
    );
    return view;
  }

  void show([String profile = 'default']) =>
      updates[profile]!.add(api.PhoneBrowserUpdate.view(view: view));

  Future<void> close() async {
    for (final stream in updates.values) {
      await stream.close();
    }
  }
}

// Both tabs intentionally report the same URL: only the active engine flags
// can tell whether a history action is available.
api.PhoneBrowserView historyView({int tab = 1, bool? back, bool? forward}) =>
    api.PhoneBrowserView(
      session: BigInt.one,
      url: 'https://example.com',
      title: 'Example',
      lease: Uint8List(16),
      running: true,
      tabs: [
        for (final id in [1, 2])
          api.PhoneBrowserTab(
            id: id, url: 'https://example.com', title: 'Example', active: id == tab,
            canGoBack: id == tab ? back : true,
            canGoForward: id == tab ? forward : true,
          ),
      ],
    );

Future<BrowserBridge> browser(WidgetTester tester, {bool page = true}) async {
  tester.view.physicalSize = const Size(390, 844);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  const audio = MethodChannel('bot.kanto.flutter/browser_audio');
  tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
    audio,
    (_) async => null,
  );
  addTearDown(
    () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      audio,
      null,
    ),
  );
  final bridge = BrowserBridge();
  await tester.pumpWidget(
    MaterialApp(
      theme: kantoTheme(Brightness.dark),
      home: WorkspacePanel(bridge: bridge, machineId: 'a', chatId: 1),
    ),
  );
  await tester.pumpAndSettle();
  await tester.tap(find.text('Browser'));
  await tester.pumpAndSettle();
  if (!page) {
    bridge.view = api.PhoneBrowserView(
      session: BigInt.one,
      url: 'about:blank',
      title: '',
      tabs: const [],
      lease: Uint8List(0),
      running: false,
      agentGrant: 'none',
      heldElsewhere: false,
    );
  }
  bridge.show();
  await tester.pumpAndSettle();
  addTearDown(() async {
    await tester.pumpWidget(const SizedBox());
    await bridge.close();
  });
  return bridge;
}

Finder get address => find.widgetWithText(TextField, 'Search or enter address');
Finder get pageText => find.widgetWithText(TextField, 'Text for the page');

Future<void> pageKeyboard(WidgetTester tester) async {
  await tester.tap(find.byTooltip('More'));
  await tester.pumpAndSettle();
  await tester.tap(find.text('Page keyboard'));
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('A blank tab is empty, ready to type, with no status', (
    tester,
  ) async {
    await browser(tester, page: false);
    for (final label in ['Google', 'Wikipedia', 'GitHub', 'YouTube']) {
      expect(find.text(label), findsNothing);
    }
    expect(tester.widget<TextField>(address).focusNode?.hasFocus, isTrue);
    expect(find.byTooltip('Reload'), findsNothing);
    expect(find.text('Connecting…'), findsNothing);
    expect(find.text('Online'), findsNothing);
    expect(find.text('You control this browser.'), findsNothing);
    expect(find.text('Browser'), findsNothing);
    expect(find.text('Keyboard'), findsNothing);
  });

  testWidgets(
    'The address pill spans the row and keeps Reload and Clear inside',
    (tester) async {
      final bridge = await browser(tester);
      // At rest the address reads short.
      expect(find.text('example.com'), findsOneWidget);
      await tester.tap(find.byTooltip('Reload'));
      await tester.pumpAndSettle();
      expect(bridge.inputs.last, (
        'default',
        api.PhoneBrowserAction.reload,
        '',
      ));
      expect(find.byTooltip('Reload'), findsOneWidget);
      expect(find.byTooltip('Browser settings'), findsNothing);
      expect(find.byTooltip('Page keyboard'), findsNothing);
      // Editing shows the whole address and swaps Reload for Clear.
      await tester.tap(address);
      await tester.pumpAndSettle();
      expect(find.text('https://example.com'), findsOneWidget);
      expect(find.byTooltip('Reload'), findsNothing);
      await tester.tap(find.byTooltip('Clear'));
      await tester.pumpAndSettle();
      expect(find.text('https://example.com'), findsNothing);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets('Back and Forward follow only the active remote tab', (tester) async {
    final bridge = await browser(tester);
    Future<void> show({int tab = 1, bool? back, bool? forward}) async {
      bridge.view = historyView(tab: tab, back: back, forward: forward);
      bridge.show();
      await tester.pumpAndSettle();
    }
    VoidCallback? button(String label) => tester.widget<ToolPress>(
      find.byWidgetPredicate((w) => w is ToolPress && w.label == label),
    ).onTap;

    await show();
    expect(button('Back'), isNull);
    expect(button('Forward'), isNull);
    await show(back: true, forward: false);
    expect(button('Back'), isNotNull);
    expect(button('Forward'), isNull);
    final back = Completer<api.PhoneBrowserView>();
    bridge.pendingInput = back;
    await tester.tap(find.byTooltip('Back'));
    // The workspace toolbar receives the browser state on the next frame.
    await tester.pump();
    await tester.pump();
    expect(button('Back'), isNull);
    expect(button('Forward'), isNull);
    expect(bridge.inputs.last, ('default', api.PhoneBrowserAction.back, '1:1'));
    back.complete(historyView(back: false, forward: true));
    await tester.pumpAndSettle();
    expect(button('Back'), isNull);
    expect(button('Forward'), isNotNull);

    final forward = Completer<api.PhoneBrowserView>();
    bridge.pendingInput = forward;
    await tester.tap(find.byTooltip('Forward'));
    // The workspace toolbar receives the browser state on the next frame.
    await tester.pump();
    await tester.pump();
    expect(button('Forward'), isNull);
    expect(bridge.inputs.last, ('default', api.PhoneBrowserAction.forward, '1:1'));
    forward.complete(historyView(back: true, forward: false));
    await tester.pumpAndSettle();
    expect(button('Back'), isNotNull);
    expect(button('Forward'), isNull);

    bridge.pendingInput = null;
    bridge.refuseActions = true;
    await tester.tap(find.byTooltip('Back'));
    await tester.pumpAndSettle();
    expect(find.text("Couldn't go back. Try again."), findsOneWidget);
    expect(button('Back'), isNotNull);
    await show(tab: 2, back: false, forward: true);
    await tester.tap(find.byTooltip('Forward'));
    await tester.pumpAndSettle();
    expect(find.text("Couldn't go forward. Try again."), findsOneWidget);
    expect(button('Forward'), isNotNull);
    await show(tab: 2);
    expect(button('Back'), isNull);
    expect(button('Forward'), isNull);
  });

  testWidgets('Blank tab lists recent pages and opens the chosen address', (tester) async {
    final bridge = await browser(tester);
    bridge.view = api.PhoneBrowserView(
      session: BigInt.one,
      url: 'https://example.org/guide',
      title: 'Guide',
      tabs: const [],
      lease: Uint8List(16),
      running: true,
    );
    bridge.show();
    await tester.pumpAndSettle();
    bridge.view = api.PhoneBrowserView(
      session: BigInt.one,
      url: 'about:blank', title: '', tabs: const [], lease: Uint8List(16), running: true,
    );
    bridge.show();
    await tester.pumpAndSettle();
    expect(find.text('Recent'), findsOneWidget);
    expect(tester.getTopLeft(find.text('example.org')).dy,
        lessThan(tester.getTopLeft(find.text('example.com').last).dy));
    await tester.tap(find.text('example.org'));
    await tester.pumpAndSettle();
    expect(bridge.inputs.last, (
      'default', api.PhoneBrowserAction.navigate, 'https://example.org/guide',
    ));
  });

  testWidgets('Address uses Google search and opens local and remote hosts', (
    tester,
  ) async {
    final bridge = await browser(tester);
    for (final entry in [
      ('hello world', 'https://www.google.com/search?q=hello%20world'),
      ('localhost:8080/path', 'http://localhost:8080/path'),
      ('example.com', 'https://example.com'),
      ('https://example.org/a', 'https://example.org/a'),
    ]) {
      await tester.enterText(address, entry.$1);
      await tester.testTextInput.receiveAction(TextInputAction.go);
      await tester.pumpAndSettle();
      expect(bridge.inputs.last, (
        'default',
        api.PhoneBrowserAction.navigate,
        entry.$2,
      ));
    }
  });

  testWidgets(
    'More changes the real grant and profile, then dismisses outside',
    (tester) async {
      final bridge = await browser(tester);
      await tester.tap(find.byTooltip('More'));
      await tester.pumpAndSettle();
      expect(find.text('Profile'), findsOneWidget);
      expect(find.text('Agent access'), findsOneWidget);
      for (final entry in [
        ('Watch', 'read_only'),
        ('Use', 'full'),
        ('Off', 'none'),
      ]) {
        await tester.tap(find.text(entry.$1));
        await tester.pumpAndSettle();
        expect(bridge.grants.last, ('default', entry.$2));
        expect(
          find.bySemanticsLabel('Agent access: ${entry.$1}'),
          findsOneWidget,
        );
      }
      await tester.tap(find.byType(DropdownButton<String>));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Personal').last);
      await tester.pumpAndSettle();
      expect(bridge.controls, contains(('default', false)));
      expect(bridge.updates.keys, contains('personal'));
      bridge.show('personal');
      await tester.pumpAndSettle();
      await tester.tapAt(const Offset(20, 300));
      await tester.pumpAndSettle();
      expect(find.text('Agent access'), findsNothing);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'Page keyboard types text, preserves refused drafts and sends every key',
    (tester) async {
      final bridge = await browser(tester);
      await pageKeyboard(tester);
      expect(pageText, findsOneWidget);
      await tester.enterText(pageText, 'draft');
      bridge.refuseText = true;
      await tester.pump();
      await tester.tap(find.text('Send to page'));
      await tester.pump();
      expect(bridge.inputs.single.$3, 'draft');
      expect(tester.widget<TextField>(pageText).controller!.text, 'draft');
      expect(find.text("Couldn't type that. Try again."), findsOneWidget);
      expect(find.textContaining('Text refused.'), findsNothing);
      bridge.refuseText = false;
      await tester.tap(find.text('Send to page'));
      await tester.pumpAndSettle();
      expect(bridge.inputs.last, (
        'default',
        api.PhoneBrowserAction.type,
        'draft',
      ));
      expect(tester.widget<TextField>(pageText).controller!.text, isEmpty);
      for (final entry in [
        ('Esc', 'Escape'),
        ('Tab', 'Tab'),
        ('Enter', 'Enter'),
        ('Backspace', 'Backspace'),
        ('←', 'ArrowLeft'),
        ('↑', 'ArrowUp'),
        ('↓', 'ArrowDown'),
        ('→', 'ArrowRight'),
      ]) {
        await tester.tap(find.text(entry.$1));
        await tester.pumpAndSettle();
        expect(bridge.inputs.last, (
          'default',
          api.PhoneBrowserAction.press,
          entry.$2,
        ));
      }
      for (final entry in [
        ('Scroll up', api.PhoneBrowserAction.scrollUp),
        ('Scroll down', api.PhoneBrowserAction.scrollDown),
      ]) {
        await tester.tap(find.text(entry.$1));
        await tester.pumpAndSettle();
        expect(bridge.inputs.last, ('default', entry.$2, ''));
      }
      await pageKeyboard(tester);
      expect(pageText, findsNothing);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets('Typing acknowledgement never clears newer text', (tester) async {
    final bridge = await browser(tester);
    await pageKeyboard(tester);
    await tester.enterText(pageText, 'sent');
    bridge.pendingInput = Completer<api.PhoneBrowserView>();
    await tester.tap(find.text('Send to page'));
    await tester.pump();
    await tester.enterText(pageText, 'new draft');
    bridge.pendingInput!.complete(bridge.view);
    await tester.pumpAndSettle();
    expect(tester.widget<TextField>(pageText).controller!.text, 'new draft');
  });

  testWidgets('Agent Use is observed until explicit Take control', (
    tester,
  ) async {
    final bridge = await browser(tester);
    bridge.view = api.PhoneBrowserView(
      session: BigInt.one,
      url: 'https://example.com',
      title: '',
      tabs: const [],
      lease: Uint8List(0),
      running: true,
      agentGrant: 'full',
      heldElsewhere: false,
    );
    bridge.show();
    await tester.pumpAndSettle();
    expect(
      find.text(
        'The agent can use this browser. Open Browser to take control.',
      ),
      findsNothing,
    );
    expect(bridge.controls, isEmpty);
    await tester.tap(find.byTooltip('More'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Take control'));
    await tester.pumpAndSettle();
    expect(bridge.controls, [('default', true)]);
  });

  testWidgets('A bad browser frame leaves the last good picture in place', (
    tester,
  ) async {
    final bridge = await browser(tester);
    final updates = bridge.updates['default']!;
    expect(find.text('Loading…'), findsNothing);
    Future<void> sendFrame(String data) async {
      updates.add(
        api.PhoneBrowserUpdate.frame(data: data, width: 1, height: 1),
      );
      // The codec and frame callbacks arrive on the real clock, while
      // their Dart continuations run on the test clock.
      await tester.pump();
      for (var turn = 0; turn < 3; turn++) {
        await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 100)),
        );
        await tester.pump();
      }
    }

    await sendFrame(
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAACklEQVR4nGMAAQAABQABDQottAAAAABJRU5ErkJggg==',
    );
    final picture = find.byType(RawImage);
    final last = tester.widget<RawImage>(picture).image;
    await sendFrame('AAAA');
    expect(tester.widget<RawImage>(picture).image, same(last));
    expect(find.textContaining('browser picture'), findsNothing);
  });

  testWidgets('Watch and audio recover quietly without repeating input', (
    tester,
  ) async {
    final bridge = await browser(tester);
    final audio = <String>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('bot.kanto.flutter/browser_audio'),
      (call) async {
        audio.add(call.method);
        if (call.method == 'push' && !audio.contains('stop')) {
          throw PlatformException(code: 'RAW AUDIO');
        }
        return null;
      },
    );
    final updates = bridge.updates['default']!;
    const packet = api.PhoneBrowserUpdate.audio(
      data: 'AAAAAA==',
      sampleRate: 48000,
      channels: 2,
    );
    await tester.tap(find.byTooltip('Reload'));
    await tester.pumpAndSettle();
    updates.add(packet);
    await tester.pumpAndSettle();
    expect(audio, ['start', 'push', 'stop']);
    updates.addError(StateError('RAW WATCH'));
    await tester.pumpAndSettle();
    expect(find.text('example.com'), findsOneWidget);
    expect(find.textContaining('RAW'), findsNothing);
    expect(find.text('Connection ended.'), findsNothing);
    expect(find.text('Connecting…'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
    expect(bridge.watches, 2);
    bridge.show();
    updates.add(packet);
    await tester.pumpAndSettle();
    expect(audio, ['start', 'push', 'stop', 'stop', 'start', 'push']);
    expect(bridge.inputs, hasLength(1));
  });

  testWidgets('Only explicit rejected browser actions show safe toasts', (
    tester,
  ) async {
    final bridge = await browser(tester);
    bridge.refuseActions = true;
    final audio = <String>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      const MethodChannel('bot.kanto.flutter/browser_audio'),
      (call) async {
        audio.add(call.method);
        if (call.method == 'start') throw PlatformException(code: 'RAW AUDIO');
        return null;
      },
    );
    await tester.enterText(address, 'another.example');
    await tester.testTextInput.receiveAction(TextInputAction.go);
    await tester.pumpAndSettle();
    expect(bridge.inputs.single.$3, 'https://another.example');
    expect(
      tester.widget<TextField>(address).controller!.text,
      'another.example',
    );
    expect(audio, ['start', 'stop']);
    final openNotice = find.text("Couldn't open the page. Try again.");
    expect(openNotice, findsOneWidget);
    expect(find.textContaining("Couldn't play audio"), findsNothing);
    await tester.tap(find.byTooltip('Reload'));
    await tester.pumpAndSettle();
    expect(bridge.inputs.last.$2, api.PhoneBrowserAction.reload);
    expect(openNotice, findsOneWidget);
    await tester.enterText(address, 'new draft');
    await tester.pump();
    expect(openNotice, findsNothing);

    bridge.view = api.PhoneBrowserView(
      session: BigInt.one,
      url: 'https://example.com',
      title: '',
      tabs: const [],
      lease: Uint8List(0),
      running: true,
      agentGrant: 'none',
    );
    bridge.show();
    await tester.pumpAndSettle();
    bridge.show();
    await tester.pumpAndSettle();
    expect(bridge.controls, [('default', true)]);
    expect(find.text("Couldn't take control. Try again."), findsNothing);

    await tester.tap(find.byTooltip('More'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Watch'));
    await tester.pumpAndSettle();
    expect(bridge.grants, [('default', 'read_only')]);
    expect(find.text("Couldn't change access. Try again."), findsOneWidget);
    await tester.tap(find.text('Take control'));
    await tester.pumpAndSettle();
    expect(bridge.controls, [('default', true), ('default', true)]);
    expect(find.text("Couldn't change access. Try again."), findsNothing);
    expect(find.text("Couldn't take control. Try again."), findsOneWidget);
    expect(find.textContaining('RAW'), findsNothing);
  });
}
