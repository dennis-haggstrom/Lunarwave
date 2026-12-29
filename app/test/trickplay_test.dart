import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/rust/api/palantiri.dart';
import 'package:palantiri/src/ui/trickplay.dart';

/// A sheet of 10 × 10 pictures, as the server makes them, all of one colour.
Future<Uint8List> _sheet(int n) async {
  final r = ui.PictureRecorder();
  Canvas(r).drawColor(Color.fromARGB(255, 10 * n, 100, 50), BlendMode.src);
  final img = await r.endRecording().toImage(3200, 1800);
  final b = await img.toByteData(format: ui.ImageByteFormat.png);
  img.dispose();
  return b!.buffer.asUint8List();
}

void main() {
  testWidgets('A long film: pictures at once, and never much memory', (t) async {
    await t.runAsync(() async {
      final sheets = [for (var n = 0; n < 16; n++) await _sheet(n)];
      var together = 0, most = 0;
      final trick = Trickplay.from(
        () async => ThumbsInfo(
            ready: true, interval: 10, width: 320, height: 180, cols: 10, rows: 10, count: 1580, sheetUrls: [for (var n = 0; n < 16; n++) '$n']),
        (url) async {
          most = ++together > most ? together : most;
          await Future<void>.delayed(const Duration(milliseconds: 5));
          together--;
          return sheets[int.parse(url)];
        },
        ahead: true,
      );
      var held = 0;
      trick.addListener(() => held = trick.held > held ? trick.held : held);
      Future<void> until(bool Function() ok) async {
        for (var i = 0; i < 400 && !ok(); i++) {
          await Future<void>.delayed(const Duration(milliseconds: 25));
          t.binding.scheduleFrame();
          t.binding.handleBeginFrame(null);
          t.binding.handleDrawFrame();
        }
        expect(ok(), isTrue, reason: 'held ${trick.held}, ${trick.info}');
      }

      // All of the film is there without anyone having asked.
      await until(() => trick.held >= 16 * 800 * 450 * 4);
      for (var s = 0.0; s < 15800; s += 30) {
        expect(trick.at(s), isNotNull, reason: 'at $s');
      }
      // Resting on a place brings the sharp picture.
      await until(() => trick.at(9000)!.$1.width == 3200);
      expect(trick.at(9000)!.$2.width, 320);
      // Every chapter gets its own sharp picture.
      final chapters = [for (var c = 0; c < 40; c++) c * 390.0];
      await until(() => chapters.map((c) => trick.chapter(c)!.$1.width).toList().every((w) => w == 320));
      expect(most, 1);
      // 16 small sheets, one full one and the chapters: it was 370 MB.
      expect(held, lessThan(60 * 1000 * 1000));
      trick.dispose();
    });
  });
}
