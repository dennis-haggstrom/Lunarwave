import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:palantiri/src/ui/wave.dart';

void main() {
  // The curtain times itself by the real clock, so these wait for real.
  Future<void> wait(WidgetTester t, int ms) async {
    for (var i = 0; i < ms ~/ 100; i++) {
      await t.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
      await t.pump(const Duration(milliseconds: 100));
    }
  }

  Finder touchable() => find.text('page').hitTestable();

  testWidgets('the start waits for Home, then goes away for good', (t) async {
    homeReady.value = false;
    await t.pumpWidget(const StartCurtain()); // before the app is ready
    expect(t.takeException(), isNull);
    await t.pumpWidget(const MaterialApp(home: StartCurtain(waitForHome: true, child: Center(child: Text('page')))));
    await wait(t, 2500);
    expect(touchable(), findsNothing);
    homeReady.value = true;
    await wait(t, 1800);
    expect(touchable(), findsOneWidget);
  });
}
