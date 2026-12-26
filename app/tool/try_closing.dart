import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:palantiri/src/self_update.dart';
import 'package:palantiri/src/updates.dart';

/// An "old version" for .github/workflows/try-self-update.yml: a window that
/// has an unpacked update waiting (UPDATE_STAGE), as after a download.
/// Closing it should put that version in its place.
void main(List<String> args) async {
  if (args.isNotEmpty && args.first == '--finish-update') {
    await finishWindowsUpdate(args);
    exit(0);
  }
  if (await startsLater()) exit(0);
  WidgetsFlutterBinding.ensureInitialized();
  await SelfUpdate.init();
  // ignore: invalid_use_of_visible_for_testing_member
  SelfUpdate.pretend(const AppUpdate(9002, 'Lunarwave-windows.zip', 0), Platform.environment['UPDATE_STAGE']!);
  runApp(const ColoredBox(color: Color(0xFF223355)));
}
