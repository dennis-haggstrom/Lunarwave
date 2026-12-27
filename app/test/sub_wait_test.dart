import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/sub_wait.dart';

void main() {
  late HttpServer server;
  late Future<void> Function(HttpRequest, int) answer;
  var asked = 0;
  Uri url() => Uri.parse('http://127.0.0.1:${server.port}/subtitles/0?token=x');
  const soon = Duration(milliseconds: 10);

  setUp(() async {
    asked = 0;
    server = await HttpServer.bind('127.0.0.1', 0);
    server.listen((r) => answer(r, ++asked).catchError((_) {}));
  });
  tearDown(() => server.close(force: true));

  Future<void> say(HttpRequest r, int status) async {
    r.response.statusCode = status;
    r.response.write('WEBVTT');
    await r.response.close();
  }

  test('waits for a server that takes longer than a player would', () async {
    answer = (r, _) async {
      await Future<void>.delayed(const Duration(seconds: 6));
      await say(r, 200);
    };
    expect(await subtitlesReady(url(), wanted: () => true), isTrue);
    expect(asked, 1);
  });

  test('asks again after trouble, not after a no', () async {
    answer = (r, n) => say(r, n < 3 ? 503 : 200);
    expect(await subtitlesReady(url(), wanted: () => true, pause: soon), isTrue);
    expect(asked, 3);
    asked = 0;
    answer = (r, _) => say(r, 404);
    expect(await subtitlesReady(url(), wanted: () => true, pause: soon), isFalse);
    expect(asked, 1);
  });

  test('another choice meanwhile: these are not turned on', () async {
    var wanted = true;
    answer = (r, _) async {
      wanted = false;
      await say(r, 200);
    };
    expect(await subtitlesReady(url(), wanted: () => wanted), isFalse);
  });

  test('gives up in the end', () async {
    answer = (r, _) => say(r, 503);
    expect(await subtitlesReady(url(), wanted: () => true, pause: soon, patience: const Duration(milliseconds: 100)), isFalse);
  });
}
