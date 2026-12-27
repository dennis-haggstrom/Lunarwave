import 'dart:async';
import 'dart:io';

/// Waits until the server has the subtitles at [url] ready to hand out.
///
/// It may have to pull them out of a big film first, and the players stop
/// waiting after a few seconds. The server keeps what it pulled out, so once
/// this has an answer the player gets one at once. False when there is
/// nothing to get, or not within [patience]. [wanted] turning false (another
/// choice was made, the player closed) stops the waiting.
Future<bool> subtitlesReady(
  Uri url, {
  required bool Function() wanted,
  Duration patience = const Duration(minutes: 5),
  Duration pause = const Duration(seconds: 2),
}) async {
  final end = DateTime.now().add(patience);
  while (wanted() && DateTime.now().isBefore(end)) {
    final client = HttpClient()..connectionTimeout = const Duration(seconds: 10);
    try {
      final left = end.difference(DateTime.now());
      final r = await (await client.getUrl(url)).close().timeout(left);
      await r.drain<void>().timeout(left);
      if (r.statusCode == HttpStatus.ok) return wanted();
      // Not there, or not allowed: asking again won't help.
      if (r.statusCode < 500) return false;
    } catch (_) {
      // The connection: once more, in a moment.
    } finally {
      client.close(force: true);
    }
    await Future<void>.delayed(pause);
  }
  return false;
}
