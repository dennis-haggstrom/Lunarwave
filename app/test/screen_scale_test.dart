import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/ui/screen_scale.dart';

void main() {
  double pc(double w, double h) => ScreenScale.factor(Size(w, h), tv: false);
  double tv(double w, double h) => ScreenScale.factor(Size(w, h), tv: true);

  test('computers: normal up to Full HD, then it grows', () {
    expect(pc(800, 600), 1);
    expect(pc(1366, 768), 1);
    expect(pc(1920, 1080), 1);
    expect(pc(2560, 1440), closeTo(1.28, .01));
    expect(pc(3840, 2160), closeTo(1.80, .01));
    // Ultrawide goes by its height, a tall window by its width.
    expect(pc(3440, 1440), pc(2560, 1440));
    expect(pc(1440, 2560), 1);
  });

  test('TVs always get the layout made for them', () {
    expect(tv(960, 540), 1);
    expect(tv(1280, 720), closeTo(4 / 3, .001));
    expect(tv(1920, 1080), 2);
  });

  testWidgets('touches land where things are drawn', (t) async {
    t.view.physicalSize = const Size(3840, 2160);
    t.view.devicePixelRatio = 1;
    addTearDown(t.view.reset);
    var hits = 0;
    Size? seen;
    await t.pumpWidget(ScreenScale(
      child: Builder(builder: (context) {
        seen = MediaQuery.sizeOf(context);
        return Align(
          alignment: Alignment.bottomRight,
          child: GestureDetector(onTap: () => hits++, child: const ColoredBox(color: Color(0xFFFFFFFF), child: SizedBox(width: 50, height: 50))),
        );
      }),
    ));
    expect(seen!.width, closeTo(3840 / 1.8025, 1));
    await t.tapAt(const Offset(3840 - 80, 2160 - 80));
    expect(hits, 1);
  });
}
