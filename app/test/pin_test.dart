import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:palantiri/src/session.dart';
import 'package:palantiri/src/ui/avatar.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// Small and sideways: dialogs scroll instead of hiding their lower half.
void main() {
  Future<void> pump(WidgetTester t, Future<void> Function(BuildContext) open) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(800, 360);
    addTearDown(t.view.reset);
    await t.pumpWidget(MaterialApp(home: Builder(builder: (c) => TextButton(onPressed: () => open(c), child: const Text('open')))));
    await t.tap(find.text('open'));
    await t.pumpAndSettle();
  }

  testWidgets('the PIN pad reaches 0 on a phone on its side', (t) async {
    SharedPreferences.setMockInitialValues({});
    final s = await Session.restore();
    await pump(t, (c) => askPin(c, s, 'Sam', 'x'));
    expect(t.takeException(), isNull);
    await t.ensureVisible(find.text('0'));
    await t.tap(find.text('0'));
    await t.pump();
    expect(find.bySemanticsLabel('1 of 4 digits'), findsOneWidget);
  });

  testWidgets('every picture can be reached', (t) async {
    await pump(t, (c) => pickAvatar(c, 'Sam', null));
    expect(t.takeException(), isNull);
  });
}
