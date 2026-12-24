// TEMPORARY (removed before release): night mode in the real Android players.
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:media_kit/media_kit.dart';
import 'package:palantiri/src/exo_player.dart';
import 'package:palantiri/src/night_sound.dart';

const exo = bool.fromEnvironment('EXO');
const ch = MethodChannel('palantiri/device');

/// Six seconds of quiet talk (a tone), six of loud noise, twice over.
Future<String> film() async {
  const rate = 48000, secs = 48;
  final r = Random(1);
  final pcm = Int16List(rate * secs * 2);
  for (var i = 0; i < rate * secs; i++) {
    final loud = (i ~/ rate) % 12 >= 6;
    final v = loud ? (r.nextDouble() * 2 - 1) * 0.6 : 0.04 * sin(2 * pi * 900 * i / rate);
    pcm[i * 2] = pcm[i * 2 + 1] = (v * 32767).round();
  }
  final h = ByteData(44);
  void s(int at, String t) { for (var i = 0; i < t.length; i++) { h.setUint8(at + i, t.codeUnitAt(i)); } }
  s(0, 'RIFF'); h.setUint32(4, 36 + pcm.lengthInBytes, Endian.little); s(8, 'WAVEfmt ');
  h.setUint32(16, 16, Endian.little); h.setUint16(20, 1, Endian.little); h.setUint16(22, 2, Endian.little);
  h.setUint32(24, rate, Endian.little); h.setUint32(28, rate * 4, Endian.little); h.setUint16(32, 4, Endian.little); h.setUint16(34, 16, Endian.little);
  s(36, 'data'); h.setUint32(40, pcm.lengthInBytes, Endian.little);
  final f = File('${await ch.invokeMethod<String>('cacheDir')}/night.wav');
  await f.writeAsBytes([...h.buffer.asUint8List(), ...pcm.buffer.asUint8List()]);
  return f.path;
}

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  testWidgets('night mode', (t) async {
    await t.runAsync(() async {
      MediaKit.ensureInitialized();
      final p = exo ? Player(platformPlayer: ExoPlatformPlayer()) : Player();
      final path = await film();
      Future<(double, double)> measure() async {
        final talk = <double>[], bang = <double>[];
        for (var i = 0; i < 110; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 100));
          final at = p.state.position.inMilliseconds / 1000 % 12;
          final mb = (await ch.invokeMethod<int>('rms'))! / 100;
          if (at > 2 && at < 5) talk.add(mb);
          if (at > 8 && at < 11) bang.add(mb);
        }
        double m(List<double> l) => l.isEmpty ? -999 : l.reduce((a, b) => a + b) / l.length;
        return (m(talk), m(bang));
      }
      await p.open(Media(exo ? 'file://$path' : path));
      await Future<void>.delayed(const Duration(milliseconds: 800));
      final day = await measure();
      final ok = await NightSound.apply(p, true);
      await Future<void>.delayed(const Duration(milliseconds: 800));
      final night = await measure();
      final off = await NightSound.apply(p, false);
      await Future<void>.delayed(const Duration(milliseconds: 800));
      final back = await measure();
      final np = p.platform;
      final ao = np is NativePlayer ? '${await np.getProperty('current-ao')} session ${await np.getProperty('audiotrack-session-id')}' : 'exo';
      // ignore: avoid_print
      print('NIGHT ok=$ok off=$off ao=$ao pos=${p.state.position} day=$day night=$night back=$back');
      expect(ok, true);
      expect(day.$1, greaterThan(-90));
      expect(night.$2 - night.$1, lessThan(day.$2 - day.$1 - 6));
      expect((back.$2 - day.$2).abs(), lessThan(2));
      await p.dispose();
    });
  }, timeout: const Timeout(Duration(minutes: 3)));
}
