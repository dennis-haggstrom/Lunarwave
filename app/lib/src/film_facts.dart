import 'key_pictures.dart';

import 'mine.dart';
import 'rust/api/palantiri.dart';
import 'session.dart';

typedef SeasonBadges = ({List<String> all, Map<int, List<String>> episodes});

/// What the player has to know about a file before it can open it. Asked
/// for ahead of time (a film's page, the end of an episode) and kept for a
/// while, so pressing Play doesn't wait for the server's answers.
class FilmFacts {
  static const _keep = Duration(minutes: 10);
  static final _kept = <String, (DateTime, Future<Object?>)>{};

  static Future<T?> _ask<T extends Object>(String path, Session s, Duration timeout, T? Function(Object? r) read) {
    final now = DateTime.now();
    _kept.removeWhere((_, v) => now.difference(v.$1) > _keep);
    final key = '${s.serverUrl}$path';
    final had = _kept[key];
    if (had != null) return had.$2.then((v) => v as T?);
    final f = callServer(s, 'GET', path, timeout: timeout).then<Object?>((r) => read(r), onError: (_) => null).then((v) {
      // No answer isn't worth remembering.
      if (v == null) _kept.remove(key);
      return v;
    });
    _kept[key] = (now, f);
    return f.then((v) => v as T?);
  }

  /// Another file has come in its place.
  static void forget(MediaKind kind, int id) => _kept.removeWhere((k, _) => k.contains('${_of(kind, id)}/'));

  static String _of(MediaKind kind, int id) => '/api/${kind == MediaKind.movie ? 'movies' : 'episodes'}/$id';

  /// HDR, and a picture height that hardware decoders get wrong: not a
  /// multiple of 32 and not one of the usual sizes (1744, 1040, 2072…).
  static Future<({bool hdr, bool odd})?> picture(Session s, MediaKind kind, int id, {Duration timeout = const Duration(seconds: 8)}) =>
      _ask('${_of(kind, id)}/video', s, timeout, (r) {
        if (r is! Map) return null;
        final h = (r['height'] as num?)?.toInt() ?? 0;
        final odd = h > 0 && h % 32 != 0 && !const {480, 540, 720, 1080, 2160}.contains(h);
        return (hdr: r['hdr'] == true, odd: odd);
      });

  /// What the file on the server is, for the film's page: the picture's
  /// height, whether it is HDR or Dolby Vision, its size in bytes, and the
  /// badges ("Dolby Vision", "Dolby Digital Plus"; none from a server
  /// older than the app).
  static Future<({int height, int width, bool hdr, bool dolby, int bytes, List<String> badges})?> file(Session s, MediaKind kind, int id) =>
      _ask('${_of(kind, id)}/video?file=1', s, const Duration(seconds: 20), (r) {
        if (r is! Map) return null;
        int n(String k) => (r[k] as num?)?.toInt() ?? 0;
        return (height: n('height'), width: n('width'), hdr: r['hdr'] == true, dolby: r['dolby_vision'] == true, bytes: n('size'), badges: [if (r['badges'] case final List b) for (final x in b) '$x']);
      });

  /// The Dolby badges of a season: those every episode has, and by episode
  /// those only some have.
  static Future<SeasonBadges?> season(Session s, int show, int season) =>
      _ask('/api/shows/$show/seasons/$season/badges', s, const Duration(seconds: 40), (r) {
        if (r is! Map) return null;
        List<String> names(Object? l) => [if (l is List) for (final x in l) '$x'];
        final each = r['episodes'];
        return (all: names(r['all']), episodes: {if (each is Map) for (final e in each.entries) int.parse('${e.key}'): names(e.value)});
      });

  /// Where the key pictures are (seconds), see [nearKeyPicture].
  static Future<List<double>?> keyPictures(Session s, MediaKind kind, int id) =>
      _ask('${_of(kind, id)}/keyframes', s, const Duration(seconds: 10), (r) => r is List ? [for (final t in r) (t as num).toDouble()] : null);

  /// Asks for everything now, for a film that is likely played next.
  static void ahead(Session s, MediaKind kind, int id) {
    picture(s, kind, id);
    keyPictures(s, kind, id);
  }
}
