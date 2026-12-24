import 'package:fake_async/fake_async.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/reconnect.dart';

void main() {
  test('tries again with longer pauses, then gives up', () {
    fakeAsync((t) {
      var opened = 0;
      late Reconnect r;
      r = Reconnect(open: () => opened++, gone: 'gone');
      r.lost();
      r.lost(); // the same break, heard of twice
      expect(r.note.value, 'Reconnecting…');
      t.elapse(const Duration(seconds: 1));
      expect(opened, 1);
      r.lost();
      t.elapse(const Duration(seconds: 1));
      expect(opened, 1);
      t.elapse(const Duration(seconds: 1));
      expect(opened, 2);
      // It plays: the next break starts from one second again.
      r.fine();
      expect((r.busy, r.note.value), (false, null));
      r.lost();
      t.elapse(const Duration(seconds: 1));
      expect(opened, 3);
      // Left before it was back: nothing opens afterwards.
      r.lost();
      r.fine();
      t.elapse(const Duration(minutes: 1));
      expect(opened, 3);
    });
  });

  test('stopped early or really over', () {
    expect(cutOff(600, 7200, exact: true), isTrue);
    expect(cutOff(7190, 7200, exact: true), isFalse);
    // A converted film: the official length may be some minutes too long.
    expect(cutOff(6900, 7200, exact: false), isFalse);
    expect(cutOff(3000, 7200, exact: false), isTrue);
    expect(cutOff(3000, null, exact: false), isFalse);
  });
}
