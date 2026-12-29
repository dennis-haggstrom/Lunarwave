import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:material_ui/material_ui.dart';

import 'plain.dart';
import 'rust/api/palantiri.dart';
import 'session.dart';
import 'ui/look_button.dart';
import 'words.dart';

/// The server said no, with its reason in plain words.
class ServerError extends HttpException {
  final int status;
  final String reason;
  /// The password was right; two-step sign-in wants a code too.
  final bool twoStep;
  ServerError._(super.message, this.status, this.reason, this.twoStep);

  factory ServerError(int status, String text) {
    try {
      final m = jsonDecode(text) as Map<String, dynamic>;
      final r = m['error'] as String;
      return ServerError._(text, status, r[0].toUpperCase() + r.substring(1), m['two_step'] == true);
    } catch (_) {
      return ServerError._(text.isEmpty ? tr('The server answered {0}', [status]) : text, status, byNumber(status), false);
    }
  }
}

/// A JSON call to the server with this person's sign-in. [server] is for
/// before anyone is signed in.
Future<dynamic> callServer(Session s, String method, String path,
    {Object? body, String? token, String? server, Duration timeout = const Duration(seconds: 10)}) async {
  final c = HttpClient()..connectionTimeout = const Duration(seconds: 6);
  try {
    final req = await c.openUrl(method, Uri.parse('${serverBase(baseUrl: server ?? s.serverUrl)}$path'));
    req.headers.set(HttpHeaders.authorizationHeader, 'Bearer ${token ?? s.token}');
    req.headers.set(HttpHeaders.acceptLanguageHeader, language.value);
    if (body != null) {
      req.headers.contentType = ContentType.json;
      req.write(jsonEncode(body));
    }
    final res = await req.close().timeout(timeout);
    final text = await res.transform(utf8.decoder).join().timeout(timeout + const Duration(seconds: 20));
    if (res.statusCode >= 300) {
      // Signed out from another device's list? Then back to sign-in.
      if (res.statusCode == 401 && token == null && server == null) unawaited(s.recheck());
      throw ServerError(res.statusCode, text);
    }
    return text.isEmpty ? null : jsonDecode(text);
  } finally {
    c.close();
  }
}

/// My list, followed shows and thumbs for whoever is signed in. Loaded once
/// per person and kept up to date as they change things.
class Mine extends ChangeNotifier {
  Mine._();
  static final instance = Mine._();

  int? _user;
  final List<(String, int)> list = [];
  final Set<int> follows = {};
  final Map<String, int> _ratings = {};
  /// This person's profile picture (null: their first letter).
  String? avatar;

  bool inList(String kind, int id) => list.contains((kind, id));
  bool following(int showId) => follows.contains(showId);

  /// 1 up, -1 down, 0 none.
  int rating(String kind, int id) => _ratings['$kind:$id'] ?? 0;

  Future<void> load(Session s, {bool force = false}) async {
    final u = s.user?.id;
    if (u == null || s.token == null || (!force && _user == u)) return;
    _user = u;
    try {
      final r = await Future.wait([
        callServer(s, 'GET', '/api/mylist'),
        callServer(s, 'GET', '/api/follows'),
        callServer(s, 'GET', '/api/ratings'),
        callServer(s, 'GET', '/api/avatars'),
      ]);
      avatar = (r[3] as Map<String, dynamic>)['$u'] as String?;
      list
        ..clear()
        ..addAll([for (final x in r[0] as List) (x['kind'] as String, x['id'] as int)]);
      follows
        ..clear()
        ..addAll((r[1] as List).cast<int>());
      _ratings
        ..clear()
        ..addAll({for (final x in r[2] as List) '${x['kind']}:${x['id']}': x['value'] as int});
      notifyListeners();
    } catch (_) {
      _user = null; // try again next time
    }
  }

  Future<void> toggleList(Session s, String kind, int id) async {
    final had = inList(kind, id);
    had ? list.remove((kind, id)) : list.insert(0, (kind, id));
    notifyListeners();
    try {
      await callServer(s, had ? 'DELETE' : 'PUT', '/api/mylist/$kind/$id');
    } catch (_) {
      had ? list.insert(0, (kind, id)) : list.remove((kind, id));
      notifyListeners();
    }
  }

  Future<void> setAvatar(Session s, String? v) async {
    avatar = (v == null || v.isEmpty) ? null : v;
    notifyListeners();
    await callServer(s, 'PUT', '/api/me/avatar', body: {'avatar': avatar});
  }

  Future<void> toggleFollow(Session s, int showId) async {
    final had = following(showId);
    had ? follows.remove(showId) : follows.add(showId);
    notifyListeners();
    try {
      await callServer(s, had ? 'DELETE' : 'PUT', '/api/follows/$showId');
    } catch (_) {
      had ? follows.add(showId) : follows.remove(showId);
      notifyListeners();
    }
  }

  /// Pressing the same thumb again takes it away.
  Future<void> rate(Session s, String kind, int id, int value) async {
    final old = rating(kind, id);
    final v = old == value ? 0 : value;
    v == 0 ? _ratings.remove('$kind:$id') : _ratings['$kind:$id'] = v;
    notifyListeners();
    try {
      await callServer(s, 'PUT', '/api/ratings/$kind/$id', body: {'value': v});
    } catch (_) {
      old == 0 ? _ratings.remove('$kind:$id') : _ratings['$kind:$id'] = old;
      notifyListeners();
    }
  }
}

/// Thumbs up and down, side by side (film and show pages, end of a film).
class Thumbs extends StatelessWidget {
  final String kind;
  final int id;
  final bool small;
  const Thumbs({required this.kind, required this.id, this.small = false, super.key});

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    return ListenableBuilder(
      listenable: Mine.instance,
      builder: (context, _) {
        final r = Mine.instance.rating(kind, id);
        Widget b(int v, IconData on, IconData off, String tip) => IconButton(
              tooltip: tip,
              iconSize: small ? 20 : 24,
              onPressed: () => Mine.instance.rate(s, kind, id, v),
              icon: Icon(r == v ? on : off, color: r == v ? const Color(0xFFE8CF95) : Colors.white70),
            );
        return Row(mainAxisSize: MainAxisSize.min, children: [
          b(1, Icons.thumb_up_rounded, Icons.thumb_up_outlined, tr('I liked it')),
          b(-1, Icons.thumb_down_rounded, Icons.thumb_down_outlined, tr('Not for me')),
        ]);
      },
    );
  }
}

/// "My list" / "In my list" on film and show pages.
class MyListButton extends StatelessWidget {
  final String kind;
  final int id;
  final ButtonLook look;
  const MyListButton({required this.kind, required this.id, this.look = ButtonLook.pill, super.key});

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    return ListenableBuilder(
      listenable: Mine.instance,
      builder: (context, _) {
        final on = Mine.instance.inList(kind, id);
        return LookButton(
          look: look,
          on: on,
          onPressed: () => Mine.instance.toggleList(s, kind, id),
          icon: on ? Icons.bookmark_rounded : Icons.bookmark_add_outlined,
          label: on ? tr('In my list') : tr('My list'),
          short: tr('My list'),
        );
      },
    );
  }
}

/// "Follow": a notice on the phone when a new episode arrives.
class FollowButton extends StatelessWidget {
  final int showId;
  final ButtonLook look;
  const FollowButton({required this.showId, this.look = ButtonLook.pill, super.key});

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    return ListenableBuilder(
      listenable: Mine.instance,
      builder: (context, _) {
        final on = Mine.instance.following(showId);
        return LookButton(
          look: look,
          on: on,
          onPressed: () => Mine.instance.toggleFollow(s, showId),
          icon: on ? Icons.notifications_active_rounded : Icons.notifications_none_rounded,
          label: on ? tr('Following') : tr('Follow'),
        );
      },
    );
  }
}

/// One thumb as a round button: up ("Like") or down ("Not for me").
class ThumbButton extends StatelessWidget {
  final String kind;
  final int id;
  final bool up;
  final ButtonLook look;
  const ThumbButton({required this.kind, required this.id, required this.look, this.up = true, super.key});

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    return ListenableBuilder(
      listenable: Mine.instance,
      builder: (context, _) {
        final on = Mine.instance.rating(kind, id) == (up ? 1 : -1);
        return LookButton(
          look: look,
          on: on,
          onPressed: () => Mine.instance.rate(s, kind, id, up ? 1 : -1),
          icon: up ? (on ? Icons.thumb_up_rounded : Icons.thumb_up_outlined) : (on ? Icons.thumb_down_rounded : Icons.thumb_down_outlined),
          label: up ? tr('Like') : tr('Not for me'),
        );
      },
    );
  }
}
