import 'dart:async';
import 'dart:io';
import 'busy_files.dart';
import 'words.dart';

/// The server answered, but asking again won't help.
class FetchRefused implements Exception {
  final int status;
  const FetchRefused(this.status);
  @override
  String toString() => tr('The server answered {0}.', [status]);
}

/// Fetches a big file to [to]. When the connection drops or goes quiet, it
/// carries on from where it was, also the next time it's called: what has
/// arrived waits in `<to>.part`. Gives up after [patience] without anything
/// new. [lost] tells whether it is waiting for the connection right now.
Future<File> fetchFile(
  Uri from,
  File to, {
  Map<String, String> headers = const {},
  int size = 0,
  void Function(double)? progress,
  void Function(bool)? lost,
  Duration quiet = const Duration(seconds: 20),
  Duration patience = const Duration(minutes: 2),
  Duration pause = const Duration(seconds: 1),
}) async {
  await to.parent.create(recursive: true);
  final part = File('${to.path}.part');
  // Which file on the server the part is of, so two are never mixed.
  final mark = File('${to.path}.from');
  var since = DateTime.now();
  var tries = 0;

  while (true) {
    final client = HttpClient()..connectionTimeout = const Duration(seconds: 10);
    try {
      final known = await mark.exists() ? await mark.readAsString() : '';
      var got = known.isNotEmpty && await part.exists() ? await part.length() : 0;

      final req = await client.getUrl(from);
      headers.forEach(req.headers.set);
      if (got > 0) req.headers.set(HttpHeaders.rangeHeader, 'bytes=$got-');
      final res = await req.close().timeout(quiet);

      final modified = res.headers.value(HttpHeaders.lastModifiedHeader) ?? '';
      final range = RegExp(r'^bytes (\d+)-\d+/(\d+)$').firstMatch(res.headers.value(HttpHeaders.contentRangeHeader) ?? '');
      var total = res.contentLength > 0 ? res.contentLength : size;
      if (res.statusCode == HttpStatus.partialContent) {
        if (range == null || int.parse(range[1]!) != got || modified != known) {
          // Another file by now: from the start.
          await _remove([part, mark]);
          continue;
        }
        total = int.parse(range[2]!);
      } else if (res.statusCode == HttpStatus.requestedRangeNotSatisfiable && got > 0) {
        // Everything had arrived already, or it's another file by now.
        final all = RegExp(r'^bytes \*/(\d+)$').firstMatch(res.headers.value(HttpHeaders.contentRangeHeader) ?? '');
        if (all != null && int.parse(all[1]!) == got && (modified.isEmpty || modified == known)) {
          return await _done(part, mark, to);
        }
        await _remove([part, mark]);
        continue;
      } else if (res.statusCode == HttpStatus.ok) {
        got = 0;
        await _remove([part, mark]);
        await mark.writeAsString(modified);
      } else if (res.statusCode >= 500) {
        throw HttpException(tr('The server answered {0}.', [res.statusCode]));
      } else {
        throw FetchRefused(res.statusCode);
      }

      final out = await part.open(mode: FileMode.append);
      try {
        await for (final chunk in res.timeout(quiet)) {
          await out.writeFrom(chunk);
          got += chunk.length;
          since = DateTime.now();
          tries = 0;
          lost?.call(false);
          if (total > 0) progress?.call((got / total).clamp(0, 1));
        }
      } finally {
        await out.close();
      }
      if (total > 0 && got < total) throw HttpException(tr('The connection was cut off.'));
      return await _done(part, mark, to);
    } on FileSystemException {
      rethrow; // A full disk doesn't get better by asking again.
    } on FetchRefused {
      rethrow;
    } catch (_) {
      if (DateTime.now().difference(since) > patience) rethrow;
      lost?.call(true);
      await Future<void>.delayed(pause * (1 << tries.clamp(0, 4)));
      tries++;
    } finally {
      client.close(force: true);
    }
  }
}

Future<File> _done(File part, File mark, File to) async {
  await _remove([to]);
  final done = await whenFree(() => part.rename(to.path));
  // Last: without the mark, a part that couldn't be renamed is fetched again.
  await _remove([mark]);
  return done;
}

Future<void> _remove(List<File> files) async {
  for (final f in files) {
    await whenFree(() async {
      if (await f.exists()) await f.delete();
    });
  }
}
