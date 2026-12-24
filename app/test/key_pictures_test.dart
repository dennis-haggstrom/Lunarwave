import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/key_pictures.dart';

void main() {
  // One every 10.4 seconds, as in most of our 4K films.
  final keys = [for (var i = 0; i < 100; i++) i * 10.4];

  test('ten seconds back always finds one, and really goes back', () {
    for (var from = 30.0; from < 60; from += 0.1) {
      final k = nearKeyPicture(keys, from: from, to: from - 10)!;
      expect(from - k, inInclusiveRange(4, 15.6));
    }
  });

  test('pressing back again and again keeps going back', () {
    var at = 300.0;
    for (var i = 0; i < 10; i++) {
      at = nearKeyPicture(keys, from: at, to: at - 10)! + 0.02;
    }
    expect(at, inInclusiveRange(160, 230));
  });

  test('long jumps land within six seconds', () {
    for (var to = 100.0; to < 130; to += 0.1) {
      expect((nearKeyPicture(keys, from: 20, to: to)! - to).abs(), lessThanOrEqualTo(6));
    }
  });

  test('none near enough: the exact spot', () {
    expect(nearKeyPicture(const [], from: 0, to: 30), null);
    expect(nearKeyPicture(const [0, 60], from: 40, to: 30), null);
  });

  test('resume starts at the key picture before the saved spot', () {
    const keys = [0.0, 10.4, 20.8];
    expect(keyPictureBefore(keys, 15), 10.4);
    expect(keyPictureBefore(keys, 10.4), 10.4);
    expect(keyPictureBefore(keys, 99), 20.8);
    expect(keyPictureBefore(const [], 5), null);
  });

  test('dragging lands on the nearest one', () {
    const keys = [0.0, 10.4, 20.8];
    expect(nearestKeyPicture(keys, 14), 10.4);
    expect(nearestKeyPicture(keys, 17), 20.8);
    expect(nearestKeyPicture(keys, 500), 20.8);
    expect(nearestKeyPicture(const [], 5), null);
  });
}
