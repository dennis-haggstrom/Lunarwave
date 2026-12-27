import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/ui/screen_scale.dart';
import 'package:palantiri/src/ui/widgets.dart';

void main() {
  test('Films and Shows on a TV: two whole rows below the bar', () {
    for (final scale in [1.0, ScreenScale.largestTvText]) {
      // 960×540 with 56 kept free at each side.
      final grid = tvGrid(960 - 112, TextScaler.linear(scale)) as SliverGridDelegateWithFixedCrossAxisCount;
      expect(grid.crossAxisCount, 7);
      // The bar takes about 76, the heading with the search field about 62.
      expect(76 + 62 + grid.mainAxisExtent! * 2 + grid.mainAxisSpacing, lessThan(540 - 14));
    }
  });
}
