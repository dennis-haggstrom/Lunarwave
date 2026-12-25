import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:material_ui/material_ui.dart';

import 'mine.dart' show ServerError;
import 'rust/api/palantiri.dart';
import 'session.dart';
import 'words.dart';

/// A watch party as the server sees it.
class PartyState {
  final String code;
  final String kind; // movie or episode
  final int id;
  final double pos;
  final bool playing;
  final String by;
  final String host;
  final int watching;

  PartyState.fromJson(Map<String, dynamic> j)
      : code = j['code'] as String,
        kind = j['kind'] as String,
        id = (j['id'] as num).toInt(),
        pos = (j['pos'] as num).toDouble(),
        playing = j['playing'] == true,
        by = j['by'] as String? ?? '',
        host = j['host'] as String? ?? '',
        watching = (j['watching'] as num?)?.toInt() ?? 0;

  MediaKind get mediaKind => kind == 'episode' ? MediaKind.episode : MediaKind.movie;
}

/// Watch together: one person starts a party in the player and shares its
/// four-digit code; others join with it (Settings › Join a watch party).
/// Play, pause and jumps from anyone happen for everyone.
class Party {
  Party._(this._session, this.code);

  final Session _session;
  final String code;

  /// This player, so it doesn't follow its own changes.
  static final client = '${Random().nextInt(1 << 32)}';

  /// The party this device is in, if any.
  static final active = ValueNotifier<Party?>(null);

  /// What this device is playing (or played last).
  static (MediaKind, int)? playing;

  static String _kind(MediaKind k) => k == MediaKind.episode ? 'episode' : 'movie';

  Uri _uri(String path) => Uri.parse('${serverBase(baseUrl: _session.serverUrl)}$path');

  static Future<Map<String, dynamic>> _call(Session s, String method, String path, [Map<String, dynamic>? body]) async {
    final c = HttpClient()..connectionTimeout = const Duration(seconds: 6);
    try {
      final req = await c.openUrl(method, Uri.parse('${serverBase(baseUrl: s.serverUrl)}$path'));
      req.headers.set(HttpHeaders.authorizationHeader, 'Bearer ${s.token}');
      if (body != null) {
        req.headers.contentType = ContentType.json;
        req.write(jsonEncode(body));
      }
      final res = await req.close().timeout(const Duration(seconds: 10));
      final text = await res.transform(utf8.decoder).join().timeout(const Duration(seconds: 10));
      if (res.statusCode == 404) throw const PartyGone();
      if (res.statusCode >= 300) throw ServerError(res.statusCode, text);
      return jsonDecode(text) as Map<String, dynamic>;
    } finally {
      c.close();
    }
  }

  /// Starts a party for what's playing now.
  static Future<PartyState> start(Session s, MediaKind kind, int id, double pos, bool playing) async {
    final st = PartyState.fromJson(
        await _call(s, 'POST', '/api/together', {'kind': _kind(kind), 'id': id, 'pos': pos, 'playing': playing, 'client': client}));
    active.value = Party._(s, st.code);
    return st;
  }

  /// Looks up a party by its code and joins it.
  static Future<PartyState> join(Session s, String code) async {
    final st = PartyState.fromJson(await _call(s, 'GET', '/api/together/${code.trim()}'));
    active.value = Party._(s, st.code);
    return st;
  }

  static void leave() => active.value = null;

  /// Tells everyone where this player is (after a play, pause or jump).
  Future<void> tell(double pos, bool playing, {MediaKind? kind, int? id}) async {
    try {
      await _call(_session, 'POST', '/api/together/$code', {
        'pos': pos,
        'playing': playing,
        'client': client,
        if (kind != null) 'kind': _kind(kind),
        'id': ?id,
      });
    } on PartyGone {
      if (active.value == this) leave();
    } catch (_) {}
  }

  /// The party's state now, then each change, until the stream is
  /// cancelled. Reconnects if the line drops.
  Stream<PartyState> follow() {
    late StreamController<PartyState> out;
    HttpClient? client;
    var stop = false;
    Future<void> run() async {
      while (!stop) {
        client = HttpClient()..connectionTimeout = const Duration(seconds: 6);
        try {
          final req = await client!.getUrl(_uri('/api/together/$code/events'));
          req.headers.set(HttpHeaders.authorizationHeader, 'Bearer ${_session.token}');
          final res = await req.close().timeout(const Duration(seconds: 20));
          if (res.statusCode == 404) {
            if (active.value == this) leave();
            break;
          }
          // The server says something every 15 seconds; silence means the
          // line is dead, however alive it looks.
          await for (final line in res.timeout(const Duration(seconds: 45)).transform(utf8.decoder).transform(const LineSplitter())) {
            if (stop) break;
            if (line.startsWith('data:')) {
              try {
                out.add(PartyState.fromJson(jsonDecode(line.substring(5).trim()) as Map<String, dynamic>));
              } catch (_) {}
            }
          }
        } catch (_) {}
        client?.close(force: true);
        if (!stop) await Future<void>.delayed(const Duration(seconds: 2));
      }
      await out.close();
    }

    out = StreamController<PartyState>(
      onListen: run,
      onCancel: () {
        stop = true;
        client?.close(force: true);
      },
    );
    return out.stream;
  }
}

class PartyGone implements Exception {
  const PartyGone();
  @override
  // As Exception('…') prints, so plain() passes the words on.
  String toString() => 'Exception: ${tr('That watch party has ended.')}';
}
