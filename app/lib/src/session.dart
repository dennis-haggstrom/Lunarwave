import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'rust/api/palantiri.dart' as api;

/// Who is signed in to which Palantíri server. All server calls go
/// through the Rust core.
class Session extends ChangeNotifier {
  final SharedPreferences _prefs;
  String serverUrl;
  String? token;
  api.UserInfo? user;

  Session._(this._prefs, this.serverUrl, this.token);

  static const defaultServer = String.fromEnvironment('PALANTIRI_SERVER');

  static Future<Session> restore() async {
    final prefs = await SharedPreferences.getInstance();
    final s = Session._(prefs, prefs.getString('server') ?? defaultServer, prefs.getString('token'));
    if (s.token != null && s.serverUrl.isNotEmpty) {
      try {
        s.user = await api.whoami(baseUrl: s.serverUrl, token: s.token!);
      } catch (_) {
        // Offline or signed out on the server: keep the token if it was only
        // a network problem, the next call will tell.
        if (s.user == null) s.token = null;
      }
    }
    return s;
  }

  bool get signedIn => token != null && user != null;

  /// "192.168.1.10" becomes "http://192.168.1.10:8420"; https addresses
  /// (behind a reverse proxy) are kept as they are.
  static String normalise(String url) {
    var u = url.trim().replaceAll(RegExp(r'/+$'), '');
    if (u.isEmpty) return u;
    if (!u.startsWith('http://') && !u.startsWith('https://')) u = 'http://$u';
    final uri = Uri.tryParse(u);
    if (uri != null && uri.scheme == 'http' && !uri.hasPort) {
      u = uri.replace(port: 8420).toString().replaceAll(RegExp(r'/+$'), '');
    }
    return u;
  }

  Future<api.ServerInfo> check(String url) => api.serverInfo(baseUrl: normalise(url));

  Future<void> signIn(String url, String name, String password, {required bool firstRun}) async {
    final base = normalise(url);
    final res = await api.signIn(
      baseUrl: base,
      name: name.trim(),
      password: password,
      device: 'Palantíri for ${defaultTargetPlatform.name}',
      firstRun: firstRun,
    );
    serverUrl = base;
    token = res.token;
    user = res.user;
    await _prefs.setString('server', base);
    await _prefs.setString('token', res.token);
    notifyListeners();
  }

  Future<void> signOut() async {
    final t = token;
    token = null;
    user = null;
    await _prefs.remove('token');
    notifyListeners();
    if (t != null) {
      try {
        await api.signOut(baseUrl: serverUrl, token: t);
      } catch (_) {}
    }
  }

  Future<api.HomeView> home() => api.home(baseUrl: serverUrl, token: token!);
  Future<List<api.Film>> films([String sort = 'title']) => api.films(baseUrl: serverUrl, token: token!, sort: sort);
  Future<api.Film> film(int id) => api.filmDetails(baseUrl: serverUrl, token: token!, id: id);
  String streamUrl(int id) => api.streamUrl(baseUrl: serverUrl, token: token!, id: id);
  Future<void> saveProgress(int id, double position, double? duration) =>
      api.saveProgress(baseUrl: serverUrl, token: token!, id: id, positionSecs: position, durationSecs: duration);
  Future<void> setWatched(int id, bool watched) =>
      api.setWatched(baseUrl: serverUrl, token: token!, id: id, watched: watched);
}

class SessionScope extends InheritedWidget {
  final Session session;
  const SessionScope({required this.session, required super.child, super.key});

  static Session of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<SessionScope>()!.session;

  @override
  bool updateShouldNotify(SessionScope old) => old.session != session;
}
