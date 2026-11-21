import 'dart:io';
import 'dart:ui' as ui;
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:kanto/src/rust/api.dart' as api;
import 'package:kanto/src/settings/connected_machines_page.dart';
import 'package:kanto/src/settings/access_devices_page.dart';
import 'package:kanto/src/settings/secrets_page.dart';
import 'package:kanto/src/settings/network_proxies_page.dart';
import 'package:kanto/src/settings/storage_data_page.dart';
import 'package:kanto/src/settings/backup_import_page.dart';
import 'package:kanto/src/settings/diagnostics_page.dart';
import 'package:kanto/src/settings/about_page.dart';
import 'package:kanto/src/theme.dart';
import '../support/fake_bridge.dart';

void main() {
  setUpAll(() async {
    for (final (family, path) in [
      ('Phone Sans', 'assets/fonts/Inter-Regular.ttf'),
      ('Phone Mono', 'assets/fonts/JetBrainsMono-Regular.ttf'),
      ('MaterialIcons', 'test/fonts/MaterialIcons-Regular.otf'),
    ]) {
      await (FontLoader(family)..addFont(
            Future.value(ByteData.sublistView(await File(path).readAsBytes())),
          ))
          .load();
    }
  });
  testWidgets('capture final eight settings pages at 390 by 844', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(780, 1688);
    tester.view.devicePixelRatio = 2;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    final bridge =
        FakeBridge(
            machines: const [
              api.MachineSummary(id: 'a', label: 'master64', isDefault: true),
            ],
          )
          ..storageSettingsValue =
              '{"infrastructure":{"storage_path":"/tmp/claude-1001/ks.q9Iv/data/blobs","vector_kind":"edge"},"usage":{"sqlite":{"bytes":1572864,"complete":true},"local_files":{"bytes":0,"complete":true},"saved_count":0,"retention":{"usage_cache_days":90}}}';
    for (final (name, page) in <(String, Widget)>[
      ('s19-machines', ConnectedMachinesPage(bridge: bridge)),
      ('s20-devices', AccessDevicesPage(bridge: bridge, machineId: 'a')),
      ('s21-secrets', SecretsPage(bridge: bridge, machineId: 'a')),
      (
        's22-network-proxies',
        NetworkProxiesPage(bridge: bridge, machineId: 'a'),
      ),
      ('s23-storage', StorageDataPage(bridge: bridge, machineId: 'a')),
      ('s24-backup-import', BackupImportPage(bridge: bridge, machineId: 'a')),
      ('s25-diagnostics', DiagnosticsPage(bridge: bridge, machineId: 'a')),
      ('s26-about-updates', AboutUpdatesPage(bridge: bridge, machineId: 'a')),
    ]) {
      await tester.pumpWidget(const SizedBox.shrink());
      final key = GlobalKey();
      await tester.pumpWidget(
        RepaintBoundary(
          key: key,
          child: MaterialApp(
            debugShowCheckedModeBanner: false,
            theme: kantoTheme(Brightness.dark),
            home: page,
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull, reason: name);
      final boundary =
          key.currentContext!.findRenderObject()! as RenderRepaintBoundary;
      await tester.runAsync(() async {
        final image = await boundary.toImage(pixelRatio: 2);
        try {
          final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
          final file = File('build/screenshots/final-settings/$name.png');
          await file.parent.create(recursive: true);
          await file.writeAsBytes(bytes!.buffer.asUint8List());
        } finally {
          image.dispose();
        }
      });
    }
  });
}
