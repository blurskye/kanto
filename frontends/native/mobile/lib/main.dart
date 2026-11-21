import 'package:flutter/material.dart';

import 'src/app.dart';
import 'src/bridge.dart';
import 'src/font_licences.dart';
import 'src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  registerFontLicences();
  await RustLib.init();
  runApp(const KantoApp(bridge: RustKantoBridge()));
}
