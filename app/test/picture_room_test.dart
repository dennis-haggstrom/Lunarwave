import 'package:flutter/painting.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/ui/widgets.dart';

void main() {
  testWidgets('a film gets the memory of the posters, and gives it back', (_) async {
    final cache = PaintingBinding.instance.imageCache;
    PictureRoom.set(48 << 20);
    expect(cache.maximumSizeBytes, 48 << 20);
    PictureRoom.filmStarts();
    expect(cache.maximumSizeBytes, 12 << 20);
    // The next episode opens before this one closes.
    PictureRoom.filmStarts();
    PictureRoom.filmEnds();
    expect(cache.maximumSizeBytes, 12 << 20);
    PictureRoom.filmEnds();
    expect(cache.maximumSizeBytes, 48 << 20);
  });
}
