import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/device.dart';

void main() {
  test('sound the TV cannot play comes from the server', () {
    const has = Device(av1: true, channels: 2, tv: true, model: 'TV');
    const not = Device(av1: true, channels: 2, tv: true, model: 'TV', dolby: false);
    expect(has.plays('eac3'), isTrue);
    expect(not.plays('EAC3'), isFalse);
    expect(has.plays('ac3'), isTrue);
    expect(not.plays('ac3'), isFalse);
    expect(has.plays('truehd'), isFalse);
    expect(not.plays('opus'), isTrue);
    expect(not.plays(null), isTrue);
  });
}
