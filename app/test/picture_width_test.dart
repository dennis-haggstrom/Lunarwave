import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/ui/widgets.dart';

void main() {
  test('pictures are asked for in the size they are drawn at', () {
    expect(pictureWidth(360, 240), 360); // never less than wished for
    expect(pictureWidth(360, 358), 480); // a card that grows a little
    expect(pictureWidth(1920, 1920), 1920); // the one fetched ahead
    expect(pictureWidth(720, 1400), 1920);
    expect(pictureWidth(3840, 5120), 3840);
  });
}
