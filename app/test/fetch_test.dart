import 'dart:io';
import 'dart:math';

import 'package:flutter_test/flutter_test.dart';
import 'package:palantiri/src/fetch.dart';

/// Sends a file like the real server, and breaks as told: [plan] has one
/// entry per question (null: send it all).
class _Server {
  final HttpServer http;
  List<int> file;
  String modified = 'Thu, 24 Dec 2026 14:52:13 GMT';
  final List<Future<void> Function(HttpRequest, int)?> plan = [];
  final asked = <String?>[];
  _Server(this.http, this.file) {
    http.listen((r) => _answer(r).catchError((_) {}));
  }

  Future<void> _answer(HttpRequest r) async {
    final range = r.headers.value('range');
    asked.add(range);
    final start = range == null ? 0 : int.parse(RegExp(r'\d+').firstMatch(range)![0]!);
    final odd = plan.isEmpty ? null : plan.removeAt(0);
    if (odd != null) return odd(r, start);
    r.response.headers.set('last-modified', modified);
    if (start >= file.length) {
      r.response.statusCode = 416;
      r.response.headers.set('content-range', 'bytes */${file.length}');
    } else {
      if (range != null) {
        r.response.statusCode = 206;
        r.response.headers.set('content-range', 'bytes $start-${file.length - 1}/${file.length}');
      }
      r.response.contentLength = file.length - start;
      r.response.add(file.sublist(start));
    }
    await r.response.close();
  }

  /// Sends [n] bytes, then cuts the connection, or goes quiet.
  Future<void> Function(HttpRequest, int) some(int n, {bool silent = false}) => (r, start) async {
        final part = start > 0;
        final socket = await r.response.detachSocket(writeHeaders: false);
        socket.write('HTTP/1.1 ${part ? '206 Partial Content' : '200 OK'}\r\nlast-modified: $modified\r\n'
            '${part ? 'content-range: bytes $start-${file.length - 1}/${file.length}\r\n' : ''}'
            'content-length: ${file.length - start}\r\n\r\n');
        socket.add(file.sublist(start, start + n));
        await socket.flush();
        if (!silent) socket.destroy();
      };
}

void main() {
  late Directory dir;
  late _Server server;
  final file = List<int>.generate(1000000, (i) => Random(i ~/ 1000).nextInt(256) ^ (i & 0xff));

  setUp(() async {
    dir = await Directory.systemTemp.createTemp('fetch');
    server = _Server(await HttpServer.bind(InternetAddress.loopbackIPv4, 0), file);
  });
  tearDown(() async {
    await server.http.close(force: true);
    await dir.delete(recursive: true);
  });

  Future<File> fetch({void Function(double)? progress, void Function(bool)? lost, int patience = 5000}) => fetchFile(
        Uri.parse('http://127.0.0.1:${server.http.port}/app.apk'),
        File('${dir.path}/app.apk'),
        progress: progress,
        lost: lost,
        quiet: const Duration(milliseconds: 300),
        patience: Duration(milliseconds: patience),
        pause: const Duration(milliseconds: 10),
      );

  test('all at once', () async {
    expect(await (await fetch()).readAsBytes(), file);
    expect(server.asked, [null]);
    expect(dir.listSync(), hasLength(1));
  });

  test('cut off again and again at a few percent, it never starts over', () async {
    server.plan.addAll([for (var i = 0; i < 12; i++) server.some(55000)]);
    final seen = <double>[];
    final lost = <bool>[];
    expect(await (await fetch(progress: seen.add, lost: lost.add)).readAsBytes(), file);
    expect(server.asked.first, isNull);
    expect(server.asked.skip(1), everyElement(startsWith('bytes=')));
    for (var i = 1; i < seen.length; i++) {
      expect(seen[i], greaterThanOrEqualTo(seen[i - 1]));
    }
    expect(seen.last, 1);
    expect(lost, contains(true));
    expect(lost.last, isFalse);
  });

  test('a connection that goes quiet is replaced', () async {
    server.plan.add(server.some(60000, silent: true));
    expect(await (await fetch()).readAsBytes(), file);
    expect(server.asked, [null, 'bytes=60000-']);
  });

  test('the server restarting is waited for', () async {
    server.plan.addAll([
      server.some(60000),
      for (var i = 0; i < 2; i++)
        (r, _) async {
          r.response.statusCode = 502;
          await r.response.close();
        },
    ]);
    expect(await (await fetch()).readAsBytes(), file);
  });

  test('a new try carries on where the last gave up', () async {
    server.plan.addAll([server.some(60000), for (var i = 0; i < 50; i++) server.some(0)]);
    await expectLater(fetch(patience: 100), throwsA(anything));
    server.plan.clear();
    server.asked.clear();
    expect(await (await fetch()).readAsBytes(), file);
    expect(server.asked, ['bytes=60000-']);
  });

  test('another file on the server by now: from the start', () async {
    server.plan.add((r, start) async {
      await server.some(60000)(r, start);
      server.file = file.reversed.toList();
      server.modified = 'Thu, 24 Dec 2026 15:52:13 GMT';
    });
    expect(await (await fetch()).readAsBytes(), file.reversed.toList());
  });

  test('all of it was there already', () async {
    await File('${dir.path}/app.apk.part').writeAsBytes(file);
    await File('${dir.path}/app.apk.from').writeAsString(server.modified);
    expect(await (await fetch()).readAsBytes(), file);
  });

  test('a refusal is told at once', () async {
    server.plan.add((r, _) async {
      r.response.statusCode = 401;
      await r.response.close();
    });
    await expectLater(fetch(), throwsA(isA<FetchRefused>()));
    expect(server.asked, hasLength(1));
  });
}
