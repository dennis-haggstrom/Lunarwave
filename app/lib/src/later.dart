import 'dart:async';
import 'dart:convert';

import 'package:shared_preferences/shared_preferences.dart';

import 'mine.dart';
import 'rust/api/palantiri.dart' show MediaKind;
import 'session.dart';

/// How far someone got while the server couldn't be reached (a download on
/// a plane, a lost connection): kept on this device and sent once it can be
/// reached again. The server keeps whatever is newest.
class Later {
  /// At most this many films and episodes.
  static const _most = 200;
  static bool _sending = false;

  static String _key(Session s) => 'later.${s.serverUrl}.${s.user?.id}';

  static Future<Map<String, dynamic>> _read(String key) async {
    final p = await SharedPreferences.getInstance();
    try {
      return jsonDecode(p.getString(key) ?? '{}') as Map<String, dynamic>;
    } catch (_) {
      return {};
    }
  }

  static Future<void> _write(String key, Map<String, dynamic> all) async {
    final p = await SharedPreferences.getInstance();
    all.isEmpty ? await p.remove(key) : await p.setString(key, jsonEncode(all));
  }

  /// One change at a time, so two don't overwrite each other.
  static Future<void> _line = Future.value();
  static Future<void> _change(String key, void Function(Map<String, dynamic>) change) => _line = _line.then((_) async {
        final all = await _read(key);
        change(all);
        await _write(key, all);
      }).catchError((_) {});

  /// Only the newest per film or episode counts.
  static Future<void> keep(Session s, MediaKind kind, int id, {double? position, double? duration, bool? watched}) {
    if (s.user == null || s.looking) return Future.value();
    return _change(_key(s), (all) {
      final k = '${kind == MediaKind.movie ? 'movies' : 'episodes'}/$id';
      all.remove(k);
      all[k] = {'pos': ?position, 'len': ?duration, 'watched': ?watched, 'at': DateTime.now().millisecondsSinceEpoch};
      while (all.length > _most) {
        all.remove(all.keys.first);
      }
    });
  }

  /// Where this person was in it, if the server hasn't been told yet.
  static Future<double?> position(Session s, MediaKind kind, int id) async {
    final v = (await _read(_key(s)))['${kind == MediaKind.movie ? 'movies' : 'episodes'}/$id'];
    return v is Map ? (v['pos'] as num?)?.toDouble() : null;
  }

  /// This one is on the server, so an older one needn't go any more.
  static Future<void> drop(Session s, MediaKind kind, int id) async {
    final key = _key(s);
    final k = '${kind == MediaKind.movie ? 'movies' : 'episodes'}/$id';
    if (!(await _read(key)).containsKey(k)) return;
    await _change(key, (all) => all.remove(k));
  }

  /// Sends what is waiting. Stops at the first sign that the server still
  /// can't be reached.
  static Future<void> send(Session s) async {
    if (_sending || s.looking || s.token == null || s.user == null) return;
    _sending = true;
    try {
      final key = _key(s), token = s.token;
      final all = await _read(key);
      for (final MapEntry(key: k, value: v) in all.entries) {
        if (s.token != token) return;
        final m = v as Map<String, dynamic>;
        final ago = ((DateTime.now().millisecondsSinceEpoch - (m['at'] as int)) / 1000).round();
        try {
          if (m['watched'] != null) {
            await callServer(s, 'POST', '/api/$k/watched', body: {'watched': m['watched'], 'ago_secs': ago < 0 ? 0 : ago});
          } else {
            await callServer(s, 'PUT', '/api/$k/progress',
                body: {'position_secs': m['pos'], 'duration_secs': m['len'], 'ago_secs': ago < 0 ? 0 : ago});
          }
        } on ServerError catch (e) {
          // Signed out, locked with a PIN or the server in trouble: later.
          // Anything else (the film is gone) won't get better.
          if (e.status == 401 || e.status == 423 || e.status == 429 || e.status >= 500) return;
        }
        // Unless something newer came in meanwhile.
        await _change(key, (now) {
          if ((now[k] as Map?)?['at'] == m['at']) now.remove(k);
        });
      }
    } catch (_) {
      // Not there yet.
    } finally {
      _sending = false;
    }
  }
}
