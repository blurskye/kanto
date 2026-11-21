import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/appearance_page.dart';
import 'package:kanto/src/settings/phone_preferences.dart';
import 'package:kanto/src/settings/phone_settings_shell.dart';
import 'package:kanto/src/theme.dart';

import 'support/fake_bridge.dart';
import 'support/golden_fonts.dart';

void main() {
  setUpAll(loadPhoneFonts);
  for (final brightness in Brightness.values) {
    testWidgets('settings_appearance (${brightness.name})', (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      final bridge = FakeBridge();
      final preferences = PhonePreferences(bridge);
      await preferences.load();
      addTearDown(preferences.dispose);
      await preferences.update(
        preferences.value!.copyWith(
          theme: brightness == Brightness.dark
              ? api.PhoneTheme.dark
              : api.PhoneTheme.light,
        ),
      );
      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: kantoTheme(brightness),
          home: PhonePreferencesScope(
            preferences: preferences,
            child: AppearancePage(bridge: bridge),
          ),
        ),
      );
      await tester.pumpAndSettle();
      for (final label in ['Kanto', 'Accent color', 'Diff colors']) {
        final rich = tester.widget<RichText>(
          find.descendant(
            of: find.text(label),
            matching: find.byType(RichText),
          ),
        );
        expect(rich.text.style?.fontWeight, FontWeight.w400);
      }
      final diff = find.ancestor(
        of: find.text('Default'),
        matching: find.byType(PhoneSettingsChoices<int>),
      );
      expect(tester.getTopLeft(diff).dy, lessThan(844));
      for (final label in ['Default', 'Colorblind', 'High contrast']) {
        final button = find.ancestor(
          of: find.text(label),
          matching: find.byType(TextButton),
        );
        expect(tester.getSize(button).width, greaterThanOrEqualTo(44));
        expect(tester.getSize(button).height, greaterThanOrEqualTo(44));
      }
      await expectLater(
        find.byType(MaterialApp),
        matchesGoldenFile('goldens/settings_appearance_${brightness.name}.png'),
      );
    });
  }
}
