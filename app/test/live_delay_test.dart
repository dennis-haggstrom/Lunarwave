import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/reconnect.dart';

void main() {
  const sec = Duration(seconds: 1);

  test('live until the picture has stood still for a while', () {
    final d = LiveDelay();
    var at = Duration.zero;
    d.tick(sec, at);
    expect(d.behind.value, null, reason: 'not started');
    for (var i = 0; i < 60; i++) {
      d.tick(sec, at += sec);
    }
    expect(d.behind.value, 0);
    for (var i = 0; i < 3; i++) {
      d.tick(sec, at);
    }
    expect(d.behind.value, 0, reason: 'a hiccup');
    for (var i = 0; i < 5; i++) {
      d.tick(sec, at);
    }
    expect(d.behind.value, 8);
    for (var i = 0; i < 60; i++) {
      d.tick(sec, at += sec);
    }
    expect(d.behind.value, 8, reason: 'it plays on, still behind');
    d.reset();
    expect(d.behind.value, null);
  });

  test('a jump in the clock of the channel is not a delay', () {
    final d = LiveDelay();
    d.tick(sec, const Duration(seconds: 100));
    d.tick(sec, const Duration(seconds: 3));
    d.tick(sec, const Duration(seconds: 9000));
    d.tick(sec, const Duration(seconds: 9001));
    expect(d.behind.value, 0);
  });
}
