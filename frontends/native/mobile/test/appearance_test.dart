import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/appearance_page.dart';
import 'package:kanto/src/settings/phone_preferences.dart';

import 'support/fake_bridge.dart';

Future<PhonePreferences> pumpAppearance(
  WidgetTester tester,
  FakeBridge bridge, {
  Future<Uint8List?> Function()? pickImage,
}) async {
  final preferences = PhonePreferences(bridge);
  await preferences.load();
  await tester.pumpWidget(
    MaterialApp(
      home: PhonePreferencesScope(
        preferences: preferences,
        child: pickImage == null
            ? AppearancePage(bridge: bridge)
            : AppearancePage(bridge: bridge, pickImage: pickImage),
      ),
    ),
  );
  await tester.pumpAndSettle();
  return preferences;
}

class _OptionsBridge extends FakeBridge {
  int reads = 0;

  @override
  Future<api.AppearanceOptions> appearanceOptions() async {
    if (++reads == 1) throw StateError('raw-options-marker');
    return super.appearanceOptions();
  }
}

void main() {
  testWidgets('options retry quietly without hiding the saved theme', (
    tester,
  ) async {
    final bridge = _OptionsBridge();
    await pumpAppearance(tester, bridge);
    expect(bridge.reads, 1);
    expect(find.text('Dark'), findsOneWidget);
    expect(find.textContaining('raw-options-marker'), findsNothing);
    expect(find.byType(PhoneSettingsToast), findsNothing);

    await tester.pump(const Duration(seconds: 1));
    await tester.scrollUntilVisible(
      find.text('125%'),
      200,
      scrollable: find.byType(Scrollable).first,
    );
    expect(bridge.reads, 2);
    expect(find.text('125%'), findsOneWidget);
  });

  testWidgets('rejected images keep the current background', (tester) async {
    const background =
        'data:image/png;base64,'
        'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=';
    final bridge = FakeBridge();
    bridge.devicePreferencesValue = bridge.devicePreferencesValue.copyWith(
      background: background,
    );
    var picks = 0;
    final preferences = await pumpAppearance(
      tester,
      bridge,
      pickImage: () async {
        if (++picks == 1) throw StateError('raw-image-marker');
        return Uint8List(4 * 1024 * 1024 + 1);
      },
    );
    final replace = find.text('Replace image or GIF');
    await tester.scrollUntilVisible(
      replace.hitTestable(),
      200,
      scrollable: find.byType(Scrollable).first,
    );
    await tester.tap(replace);
    await tester.pumpAndSettle();

    expect(picks, 1);
    expect(bridge.devicePreferencesSaves, isEmpty);
    expect(preferences.value?.background, background);
    expect(find.text("Couldn't read that image."), findsOneWidget);
    expect(find.textContaining('raw-image-marker'), findsNothing);

    await tester.tap(replace);
    await tester.pumpAndSettle();
    expect(find.text('Choose an image smaller than 4 MB.'), findsOneWidget);
    expect(bridge.devicePreferencesSaves, isEmpty);
    expect(preferences.value?.background, background);
  });

  testWidgets('the theme choice is saved on this phone', (tester) async {
    final bridge = FakeBridge();
    await pumpAppearance(tester, bridge);

    await tester.tap(find.text('Dark'));
    await tester.pumpAndSettle();

    expect(bridge.devicePreferencesSaves.single.theme, api.PhoneTheme.dark);
  });

  testWidgets('the interface scale choice is saved on this phone', (
    tester,
  ) async {
    final bridge = FakeBridge();
    await pumpAppearance(tester, bridge);

    await tester.scrollUntilVisible(
      find.text('125%'),
      200,
      scrollable: find.byType(Scrollable).first,
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('125%'));
    await tester.pumpAndSettle();

    expect(bridge.devicePreferencesSaves.single.scale, 125);
  });

  testWidgets('code size steps within its range and saves each step', (
    tester,
  ) async {
    final bridge = FakeBridge()
      ..devicePreferencesValue = phonePreferences(codeSize: 10);
    await pumpAppearance(tester, bridge);

    await tester.scrollUntilVisible(
      find.byTooltip('Decrease code size'),
      200,
      scrollable: find.byType(Scrollable).first,
    );
    final decrease = tester.widget<IconButton>(
      find.widgetWithIcon(IconButton, Icons.remove),
    );
    expect(decrease.onPressed, isNull);

    await tester.ensureVisible(find.byTooltip('Increase code size'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Increase code size'));
    await tester.pumpAndSettle();

    expect(bridge.devicePreferencesSaves.single.codeSize, 11);
    expect(find.text('11px'), findsOneWidget);
  });

  testWidgets('reduced motion choice is saved on this phone', (tester) async {
    final bridge = FakeBridge();
    await pumpAppearance(tester, bridge);

    await tester.scrollUntilVisible(
      find.text('On'),
      200,
      scrollable: find.byType(Scrollable).first,
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('On'));
    await tester.pumpAndSettle();

    expect(
      bridge.devicePreferencesSaves.single.motion,
      api.PhoneMotion.reduced,
    );
  });

  testWidgets('a choice the phone cannot save goes back and says why', (
    tester,
  ) async {
    final bridge = FakeBridge()..devicePreferencesSaveFails = true;
    final preferences = await pumpAppearance(tester, bridge);

    await tester.tap(find.text('Dark'));
    await tester.pumpAndSettle();

    expect(preferences.value?.theme, api.PhoneTheme.system);
    expect(find.byType(PhoneSettingsToast), findsOneWidget);
    expect(find.text("Couldn't save. Try again."), findsOneWidget);
    expect(find.textContaining("Couldn't save phone settings."), findsNothing);
  });
}
