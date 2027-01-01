import 'package:flutter/gestures.dart' show PointerDeviceKind;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:palantiri/src/ui/widgets.dart';

void main() {
  testWidgets('the left arrow of a row under the side menu can be pressed', (tester) async {
    const menu = 84.0;
    await tester.pumpWidget(MaterialApp(
      home: Scaffold(
        body: Stack(children: [
          UnderMenu(
            left: menu,
            child: SideRow(height: 120, pad: 140, itemCount: 30, itemWidth: 200, start: 5, itemBuilder: (_, i) => ColoredBox(color: Colors.blueGrey, child: Text('$i'))),
          ),
          // The side menu lies over the left edge, as on Home.
          const Positioned(left: 0, top: 0, bottom: 0, width: menu, child: ColoredBox(color: Colors.black)),
        ]),
      ),
    ));
    final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
    await mouse.addPointer(location: const Offset(400, 60));
    addTearDown(mouse.removePointer);
    await tester.pumpAndSettle();

    final arrow = find.byIcon(Icons.chevron_left_rounded);
    await mouse.moveTo(tester.getCenter(arrow));
    await tester.pumpAndSettle();
    expect(tester.widget<AnimatedOpacity>(find.ancestor(of: arrow, matching: find.byType(AnimatedOpacity))).opacity, 1);

    final row = tester.widget<ListView>(find.byType(ListView)).controller!;
    final before = row.offset;
    await tester.tap(arrow);
    await tester.pumpAndSettle();
    expect(row.offset, lessThan(before));
  });
}
