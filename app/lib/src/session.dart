import 'dart:math';
import 'dart:async';
import 'dart:typed_data';
import 'dart:convert';
import 'dart:io' show IOException, InternetAddress, InternetAddressType;

import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'device.dart';
import 'later.dart';
import 'tv_home.dart';
import 'words.dart';
import 'sub_look.dart';
import 'mine.dart' show ServerError, callServer;
import 'rust/api/palantiri.dart' as api;

/// The password was right, now the code from the authenticator app (or a
/// recovery code). [message] says what was wrong with the last one.
class NeedCode implements Exception {
  final String? message;
  const NeedCode(this.message);
}

/// Who is signed in to which Lunarwave server. All server calls go
/// through the Rust core.
class Session extends ChangeNotifier {
  final SharedPreferences _prefs;
  String serverUrl;
  String? token;
  api.UserInfo? _user;
  api.UserInfo? get user => _user;

  /// Kept on the device too, so the app opens at once (and away from the
  /// server) without asking the server who you are first.
  set user(api.UserInfo? u) {
    _user = u;
    if (looking) return;
    // Remember who used this device, for "Who's watching?".
    if (u != null && token != null) {
      final list = profiles;
      final old = list.where((p) => p['id'] == u.id).firstOrNull;
      list.removeWhere((p) => p['id'] == u.id);
      list.add({...?old, 'id': u.id, 'name': u.name, 'token': token, 'keeper': u.isAdmin});
      _saveProfiles(list);
    }
    if (u == null) {
      _prefs.remove('user');
    } else {
      _prefs.setString(
          'user',
          jsonEncode({
            'id': u.id,
            'name': u.name,
            'admin': u.isAdmin,
            'films': u.canFilms,
            'shows': u.canShows,
            'livetv': u.canLivetv,
            'sub': u.subLang,
          }));
    }
  }

  static api.UserInfo? _savedUser(SharedPreferences prefs) {
    try {
      final m = jsonDecode(prefs.getString('user') ?? '') as Map<String, dynamic>;
      return api.UserInfo(
        id: m['id'] as int,
        name: m['name'] as String,
        isAdmin: m['admin'] as bool,
        canFilms: m['films'] as bool,
        canShows: m['shows'] as bool,
        canLivetv: m['livetv'] as bool,
        subLang: m['sub'] as String?,
      );
    } catch (_) {
      return null;
    }
  }

  Session._(this._prefs, this.serverUrl, this.token);

  static const defaultServer = String.fromEnvironment('PALANTIRI_SERVER');

  static Future<Session> restore() async {
    final prefs = await SharedPreferences.getInstance();
    final s = Session._(prefs, encrypted(prefs.getString('server') ?? defaultServer), prefs.getString('token'));
    final saved = _savedUser(prefs);
    if (s.token != null && s.serverUrl.isNotEmpty && saved != null) {
      // Open at once with who signed in last time; ask the server quietly.
      s._user = saved;
      s._speakAs(saved.id);
      unawaited(s.recheck());
    } else if (s.token != null && s.serverUrl.isNotEmpty) {
      s._speakAs(null);
      try {
        s.user = await api.whoami(baseUrl: s.serverUrl, token: s.token!);
        unawaited(s._learnLanguage());
      } catch (_) {
        // Offline or signed out on the server: keep the token if it was only
        // a network problem, the next call will tell.
        if (s.user == null) s.token = null;
      }
    } else {
      s._speakAs(null);
    }
    return s;
  }

  /// Signed out on the server (or removed): back to sign-in. Not being able
  /// to reach the server is fine, the saved copies keep the app useful.
  Future<void> recheck() async {
    final t = token;
    if (t == null || _checking) return;
    final look = looking;
    _checking = true;
    try {
      final u = await api.whoami(baseUrl: serverUrl, token: t);
      if (token != t) return; // someone else took over meanwhile
      user = u;
      notifyListeners();
      unawaited(_learnLanguage());
      if (look) return;
      unawaited(_followMove(t));
      unawaited(Later.send(this));
      unawaited(_tellName(t));
    } catch (e) {
      if (token == t && e.toString().contains('sign in first')) {
        // A preview ends after a while; the Admin is still signed in.
        if (look) return stopLooking();
        onSignedOut?.call();
        await signOut();
      }
    } finally {
      _checking = false;
    }
  }

  bool _checking = false;

  /// Addresses this server had before. Both reach the same server, so a
  /// device signed in at an old one can go over to the new one by itself.
  static const _oldHosts = {'media.palantíri.se', 'media.xn--palantri-h2a.se'};

  /// Where a device saved at [saved] should go, when the app is built for
  /// [target]; null when it should stay where it is.
  static String? movedTo(String saved, String target) {
    final from = Uri.tryParse(saved), to = Uri.tryParse(normalise(target));
    if (from == null || to == null || to.scheme != 'https' || atHome(to.host)) return null;
    // (A Uri writes the í of the old name as %C3%AD.)
    String name(Uri u) => Uri.decodeComponent(u.host).toLowerCase();
    if (!_oldHosts.contains(name(from)) || _oldHosts.contains(name(to))) return null;
    return normalise(target);
  }

  /// Moves over once the new address really answers as this server, with
  /// this very sign-in. Until then everything stays as it was.
  Future<void> _followMove(String t) async {
    final to = movedTo(serverUrl, defaultServer);
    if (to == null) return;
    try {
      if ((await api.serverInfo(baseUrl: to)).name != 'Lunarwave') return;
      final u = await api.whoami(baseUrl: to, token: t);
      if (token != t || looking || u.id != user?.id) return;
      serverUrl = to;
      await _prefs.setString('server', to);
      notifyListeners();
    } catch (_) {} // not there yet: next time
  }

  /// Closes the pages on top of Home before the sign-in page shows.
  VoidCallback? onSignedOut;

  static String get _device => Device.name;

  /// Tells the server this device's name when it has changed (sign-ins from
  /// before the devices list were all called "android" or "windows"). Only
  /// once per sign-in, so a name given in the list stays.
  Future<void> _tellName(String t) async {
    if (_toldNames.contains(_named(t))) return;
    try {
      await callServer(this, 'PUT', '/api/devices/this', body: {'name': _device}, token: t);
      _nameTold(t);
    } catch (_) {} // an older server: next time
  }

  static String _named(String t) => '${t.substring(0, min(8, t.length))} $_device';
  List<String> get _toldNames => _prefs.getStringList('devices_named') ?? const [];

  /// The server knows it: from signing in, or just told.
  void _nameTold(String t) {
    final n = _named(t);
    if (_toldNames.contains(n)) return;
    final all = [..._toldNames, n];
    _prefs.setStringList('devices_named', all.sublist(max(0, all.length - 30)));
  }

  // ---- the language each person reads ----

  /// The words for this person, as this device knows them: their language
  /// from last time, or the device's own. null: nobody is signed in.
  void _speakAs(int? id) {
    language.value = _prefs.getString(id == null ? 'lang' : 'lang.$id') ?? deviceLanguage;
    subLook.value = SubLook.parse(id == null ? null : _prefs.getString('sublook.$id'));
  }

  void _keepLanguage(int id, String l) {
    _prefs.setString('lang.$id', l);
    _prefs.setString('lang', l); // for the sign-in page
    language.value = l;
  }

  /// The language follows the person: what they chose on any device counts
  /// here too. Someone who hasn't chosen yet gets what this device speaks.
  Future<void> _learnLanguage() async {
    final t = token, id = _user?.id, look = looking;
    if (t == null || id == null) return;
    try {
      final me = await callServer(this, 'GET', '/api/me', token: t) as Map<String, dynamic>;
      if (!me.containsKey('lang')) return; // an older server
      if (me.containsKey('sub_look') && token == t) {
        final look = SubLook.parse(me['sub_look'] as String?);
        if (!looking) _prefs.setString('sublook.$id', '$look');
        subLook.value = look;
      }
      var l = me['lang'] as String?;
      if (l == null && !look) {
        final r = await callServer(this, 'PUT', '/api/me/language', body: {'lang': _prefs.getString('lang.$id') ?? deviceLanguage, 'first': true}, token: t);
        l = (r as Map<String, dynamic>)['lang'] as String?;
      }
      if (token != t || !appLanguages.containsKey(l)) return;
      look ? language.value = l! : _keepLanguage(id, l!);
    } catch (_) {} // away from the server: as it was last time
  }

  /// For this person, on all their devices.
  Future<void> setLanguage(String l) async {
    if (looking) throw Exception(onlyLooking);
    final id = user!.id;
    await callServer(this, 'PUT', '/api/me/language', body: {'lang': l});
    _keepLanguage(id, l);
  }

  // ---- "See it as …" (an Admin previews someone's profile) ----

  /// The Admin's own sign-in while they look; null when nobody does.
  ({String token, api.UserInfo user, bool kid})? _own;
  Timer? _lookEnds;

  /// An Admin sees the app as someone else. Nothing of it is saved, here or
  /// on the server, and after a restart the app is the Admin's again.
  bool get looking => _own != null;

  Future<void> lookAs(int id) async {
    final r = await callServer(this, 'POST', '/api/people/$id/preview') as Map<String, dynamic>;
    final m = r['user'] as Map<String, dynamic>;
    onSignedOut?.call(); // back to Home, where the look starts
    _own = (token: token!, user: _user!, kid: r['kid'] == true);
    token = r['token'] as String;
    _user = _fromServer(m);
    unawaited(_learnLanguage());
    _lookEnds = Timer(Duration(seconds: (r['seconds'] as int) - 20), stopLooking);
    notifyListeners();
  }

  Future<void> stopLooking() async {
    final own = _own, t = token;
    if (own == null) return;
    _lookEnds?.cancel();
    onSignedOut?.call();
    _own = null;
    token = own.token;
    _user = own.user;
    _speakAs(own.user.id);
    api.clearSaved(); // what the preview kept
    notifyListeners();
    try {
      await callServer(this, 'DELETE', '/api/me/preview', token: t);
    } catch (_) {} // it ends by itself
  }

  static api.UserInfo _fromServer(Map<String, dynamic> m) => api.UserInfo(
        id: m['id'] as int,
        name: m['name'] as String,
        isAdmin: m['is_admin'] as bool,
        canFilms: m['can_films'] as bool,
        canShows: m['can_shows'] as bool,
        canLivetv: m['can_livetv'] as bool,
        subLang: m['sub_lang'] as String?,
      );

  bool get signedIn => token != null && user != null;

  /// An address in the house (or on Tailscale, which encrypts by itself),
  /// where plain http is fine. The Rust core has the same list (at_home).
  static bool atHome(String host) {
    host = host.toLowerCase().replaceAll(RegExp(r'^\[|\]$|\.$'), '');
    final ip = InternetAddress.tryParse(host);
    if (ip == null) {
      return !host.contains('.') ||
          const ['.local', '.lan', '.home', '.internal', '.home.arpa', '.ts.net'].any(host.endsWith);
    }
    final b = ip.rawAddress;
    if (ip.type == InternetAddressType.IPv6) {
      return ip.isLoopback || (b[0] & 0xfe) == 0xfc || (b[0] == 0xfe && (b[1] & 0xc0) == 0x80);
    }
    return b[0] == 10 ||
        b[0] == 127 ||
        (b[0] == 172 && b[1] >= 16 && b[1] < 32) ||
        (b[0] == 192 && b[1] == 168) ||
        (b[0] == 169 && b[1] == 254) ||
        (b[0] == 100 && b[1] >= 64 && b[1] < 128);
  }

  /// Outside the home the sign-in never travels unencrypted: http becomes
  /// https there.
  static String encrypted(String url) {
    final u = Uri.tryParse(url);
    if (u == null || u.scheme != 'http' || u.host.isEmpty || atHome(u.host)) return url;
    return url.replaceFirst(RegExp('^http:', caseSensitive: false), 'https:');
  }

  /// "192.168.1.10" becomes "http://192.168.1.10:8420" (the server at
  /// home), while a web address like "media.palantíri.se" becomes
  /// "https://media.palantíri.se" (behind a reverse proxy).
  static String normalise(String url) {
    var u = url.trim().replaceAll(RegExp(r'/+$'), '');
    if (u.isEmpty) return u;
    bool local(String host) =>
        RegExp(r'^[\d.]+$').hasMatch(host) || !host.contains('.') || host.endsWith('.local') || host.endsWith('.lan') || host.startsWith('[');
    if (!u.startsWith('http://') && !u.startsWith('https://')) {
      final host = u.split('/').first.split(':').first;
      u = local(host) ? 'http://$u' : 'https://$u';
    }
    u = encrypted(u);
    // A home address without a port means the server's own port.
    final m = RegExp(r'^http://([^/:\[]+)(/.*)?$').firstMatch(u);
    if (m != null && local(m[1]!)) u = 'http://${m[1]}:8420${m[2] ?? ''}';
    return u;
  }

  Future<api.ServerInfo> check(String url) => api.serverInfo(baseUrl: normalise(url));

  /// Throws [NeedCode] when the account has two-step sign-in and [code] is
  /// missing or wrong.
  Future<void> signIn(String url, String name, String password, {required bool firstRun, String? code}) async {
    final base = normalise(url);
    final unreachable = encrypted(url.trim()) != url.trim()
        ? tr('Can’t reach that server over https. Unencrypted http only works at home.')
        : tr('Can’t reach that server. Check the address and your connection, then try again.');
    final String t;
    final api.UserInfo u;
    if (firstRun) {
      final res = await api.signIn(baseUrl: base, name: name.trim(), password: password, device: _device, firstRun: true);
      t = res.token;
      u = res.user;
    } else {
      try {
        final r = await callServer(this, 'POST', '/api/auth/login',
            server: base, body: {'name': name.trim(), 'password': password, 'device': _device, 'code': ?code}) as Map<String, dynamic>;
        final m = r['user'] as Map<String, dynamic>;
        t = r['token'] as String;
        u = _fromServer(m);
      } on ServerError catch (e) {
        if (e.twoStep) throw NeedCode(code == null ? null : e.reason);
        throw Exception(e.reason);
      } on FormatException {
        throw Exception(unreachable);
      } on IOException {
        throw Exception(unreachable);
      } on TimeoutException {
        throw Exception(unreachable);
      }
    }
    serverUrl = base;
    token = t;
    user = u;
    _speakAs(u.id);
    unawaited(_learnLanguage());
    await _prefs.setString('server', base);
    await _prefs.setString('token', t);
    _nameTold(t);
    notifyListeners();
  }

  /// A TV shows a code; someone signed in elsewhere types it in.
  Future<api.SignInCodeView> startSignInCode(String url) =>
      api.startSignInCode(baseUrl: normalise(url), device: _device);

  /// True once the code was approved and this device is signed in.
  Future<bool> pollSignInCode(String url, String secret) async {
    final base = normalise(url);
    final res = await api.pollSignInCode(baseUrl: base, secret: secret);
    if (res == null) return false;
    serverUrl = base;
    token = res.token;
    user = res.user;
    _speakAs(res.user.id);
    unawaited(_learnLanguage());
    await _prefs.setString('server', base);
    await _prefs.setString('token', res.token);
    _nameTold(res.token);
    notifyListeners();
    return true;
  }

  Future<String?> approveSignInCode(String code) => api.approveSignInCode(baseUrl: serverUrl, token: token!, code: code);
  Future<void> changeMyPassword(String current, String next) =>
      api.changeMyPassword(baseUrl: serverUrl, token: token!, current: current, newPassword: next);
  /// Your own subtitle language ('' = off).
  Future<void> setMySubLang(String lang) async {
    user = await api.setMySubLang(baseUrl: serverUrl, token: token!, subLang: lang);
    notifyListeners();
  }

  /// How subtitles look, on all this person's devices. It shows at once.
  Future<void> setSubLook(SubLook look) async {
    if (looking) throw Exception(onlyLooking);
    final id = user!.id, before = subLook.value;
    subLook.value = look;
    try {
      await callServer(this, 'PUT', '/api/me/subtitles', body: {'look': '$look'});
    } catch (_) {
      if (subLook.value == look) subLook.value = before;
      rethrow;
    }
    _prefs.setString('sublook.$id', '$look');
  }

  /// Picks up changes the Admin made (like the subtitle language).
  Future<void> refreshMe() async {
    try {
      user = await api.whoami(baseUrl: serverUrl, token: token!);
    } catch (_) {}
  }

  Future<List<api.PersonInfo>> people() => api.people(baseUrl: serverUrl, token: token!);
  Future<void> addPerson(String name, String password, bool keeper,
          {bool films = true, bool shows = true, bool liveTv = true, String? subLang}) =>
      api.addPerson(
          baseUrl: serverUrl,
          token: token!,
          name: name,
          password: password,
          isAdmin: keeper,
          canFilms: films,
          canShows: shows,
          canLivetv: liveTv,
          subLang: subLang);

  /// Give films, shows and liveTv together, or none of them. subLang ''
  /// turns subtitles off by default.
  Future<void> changePerson(int id,
          {String? name, String? password, bool? keeper, bool? films, bool? shows, bool? liveTv, String? subLang}) =>
      api.changePerson(
          baseUrl: serverUrl,
          token: token!,
          id: id,
          name: name,
          password: password,
          isAdmin: keeper,
          canFilms: films,
          canShows: shows,
          canLivetv: liveTv,
          subLang: subLang);
  /// null = no age limit.
  Future<void> setPersonAge(int id, int? maxAge) => api.setPersonAge(baseUrl: serverUrl, token: token!, id: id, maxAge: maxAge);
  Future<void> removePerson(int id) => api.removePerson(baseUrl: serverUrl, token: token!, id: id);

  Future<void> signOut() async {
    if (looking) return stopLooking();
    unawaited(Device.stopRequests());
    unawaited(TvHome.clear());
    final me = user?.id;
    _saveProfiles(profiles..removeWhere((p) => p['id'] == me));
    final t = token;
    token = null;
    user = null;
    await _prefs.remove('token');
    api.clearSaved();
    notifyListeners();
    if (t != null) {
      try {
        await api.signOut(baseUrl: serverUrl, token: t);
      } catch (_) {}
    }
  }

  Future<api.HomeView> home() => api.home(baseUrl: serverUrl, token: token!);
  Future<List<api.Film>> films([String sort = 'title']) => api.films(baseUrl: serverUrl, token: token!, sort: sort);

  /// What Home, Films and Shows looked like last time (null: nothing saved).
  Future<api.HomeView?> savedHome() => api.savedHome(baseUrl: serverUrl, token: token!);
  Future<List<api.Film>?> savedFilms([String sort = 'title']) => api.savedFilms(baseUrl: serverUrl, token: token!, sort: sort);
  Future<List<api.ShowInfo>?> savedShows([String sort = 'title']) => api.savedShows(baseUrl: serverUrl, token: token!, sort: sort);
  Future<api.ThumbsInfo> thumbs(api.MediaKind kind, int id) => api.thumbs(baseUrl: serverUrl, token: token!, kind: kind, id: id);
  Future<api.Film> film(int id) => api.filmDetails(baseUrl: serverUrl, token: token!, id: id);
  Future<List<api.CollectionInfo>> collections() => api.collections(baseUrl: serverUrl, token: token!);
  Future<api.CollectionInfo> collection(int id) => api.collection(baseUrl: serverUrl, token: token!, id: id);
  /// The key for addresses that aren't made by the core (see link_key there).
  String get linkKey => Uri.parse(streamUrl(0)).queryParameters['token'] ?? '';
  String streamUrl(int id) => api.streamUrl(baseUrl: serverUrl, token: token!, id: id);

  // ---- shows and episodes ----
  Future<List<api.ShowInfo>> shows([String sort = 'title']) => api.shows(baseUrl: serverUrl, token: token!, sort: sort);
  Future<api.ShowPageView> show(int id) {
    // Fetched a moment ago when its poster was focused: use that.
    final early = _earlyShows.remove(id);
    if (early != null && DateTime.now().difference(early.$1) < const Duration(seconds: 45)) return early.$2;
    return api.showPage(baseUrl: serverUrl, token: token!, id: id);
  }

  final Map<int, (DateTime, Future<api.ShowPageView>)> _earlyShows = {};

  /// Start fetching a show's page before it is opened (focus/hover).
  void prefetchShow(int id) {
    if (token == null || _earlyShows.containsKey(id)) return;
    if (_earlyShows.length > 6) _earlyShows.remove(_earlyShows.keys.first);
    final f = api.showPage(baseUrl: serverUrl, token: token!, id: id);
    f.then((_) {}, onError: (_) {
      _earlyShows.remove(id);
    });
    _earlyShows[id] = (DateTime.now(), f);
  }
  Future<api.EpisodePageView> episode(int id) => api.episodePage(baseUrl: serverUrl, token: token!, id: id);
  Future<void> setShowWatched(int id, bool watched) =>
      api.setShowWatched(baseUrl: serverUrl, token: token!, id: id, watched: watched);

  // ---- discover and requests ----
  Future<api.DiscoverView> discover() => api.discover(baseUrl: serverUrl, token: token!);
  Future<List<api.FoundItem>> discoverRow(String name, int page) =>
      api.discoverRow(baseUrl: serverUrl, token: token!, name: name, page: page);
  Future<List<api.FoundItem>> search(String query) => api.search(baseUrl: serverUrl, token: token!, query: query);
  Future<List<api.RequestInfo>> requests() => api.requests(baseUrl: serverUrl, token: token!);
  Future<api.RequestInfo> request(api.FoundItem item, {List<int>? seasons}) => _request(item.isShow, item.tmdbId, seasons);
  Future<api.RequestInfo> requestSeasons(int tmdbId, List<int> seasons) => _request(true, tmdbId, seasons);
  Future<api.RequestInfo> _request(bool isShow, int tmdbId, List<int>? seasons) => api.makeRequest(
      baseUrl: serverUrl, token: token!, isShow: isShow, tmdbId: tmdbId, seasons: seasons == null ? null : Int32List.fromList(seasons));
  /// The seasons of a show, by its TMDB number or its id in the library.
  Future<api.ShowSeasonsView> showSeasons({int? tmdbId, int? showId}) =>
      api.showSeasons(baseUrl: serverUrl, token: token!, tmdbId: tmdbId, showId: showId);
  Future<void> removeRequest(int id) => api.removeRequest(baseUrl: serverUrl, token: token!, id: id);
  Future<api.RequestInfo> retryRequest(int id) => api.retryRequest(baseUrl: serverUrl, token: token!, id: id);
  Future<List<api.RequestInfo>> arrived() => api.arrivedRequests(baseUrl: serverUrl, token: token!);
  Future<void> markRequestSeen(int id) => api.markRequestSeen(baseUrl: serverUrl, token: token!, id: id);

  // ---- live TV ----
  Future<api.ChannelListView> channels() => api.channels(baseUrl: serverUrl, token: token!);
  Future<api.GuideView> guide({int? from, int hours = 6}) =>
      api.guide(baseUrl: serverUrl, token: token!, from: from, hours: hours);
  Future<void> setFavourite(int channel, bool favourite) =>
      api.setFavourite(baseUrl: serverUrl, token: token!, channel: channel, favourite: favourite);
  Future<void> setTvCountries(List<String> shown) =>
      api.setTvCountries(baseUrl: serverUrl, token: token!, shown: shown);
  Future<api.TvGroupsView> tvGroups() => api.tvGroups(baseUrl: serverUrl, token: token!);
  Future<void> setTvGroup({required String name, String? country, bool? ppv, required bool hidden}) =>
      api.setTvGroup(baseUrl: serverUrl, token: token!, name: name, country: country, ppv: ppv, hidden: hidden);
  String archiveUrl(int channel, int start, int stop) =>
      api.archiveUrl(baseUrl: serverUrl, token: token!, channel: channel, start: start, stop: stop);
  Future<List<api.ProgrammeInfo>> channelProgrammes(int channel) =>
      api.channelProgrammes(baseUrl: serverUrl, token: token!, channel: channel);
  String channelUrl(int channel) => api.channelUrl(baseUrl: serverUrl, token: token!, channel: channel);
  Future<api.LiveTvSettingsView> liveTvSettings() => api.livetvSettings(baseUrl: serverUrl, token: token!);
  Future<api.LiveTvSettingsView> saveLiveTvSettings({
    required String mode,
    String? m3uUrl,
    String? xmltvUrl,
    String? xtreamServer,
    String? xtreamUser,
    String? xtreamPass,
  }) =>
      api.saveLivetvSettings(
          baseUrl: serverUrl,
          token: token!,
          mode: mode,
          m3UUrl: m3uUrl,
          xmltvUrl: xmltvUrl,
          xtreamServer: xtreamServer,
          xtreamUser: xtreamUser,
          xtreamPass: xtreamPass);
  Future<api.LiveTvSettingsView> refreshLiveTv() => api.refreshLivetv(baseUrl: serverUrl, token: token!);
  Future<void> removeLiveTv() => api.removeLivetv(baseUrl: serverUrl, token: token!);
  /// Last group picked on the TV tab, per device.
  String get tvGroup => _prefs.getString('tv_group') ?? '';
  set tvGroup(String v) => _prefs.setString('tv_group', v);

  // ---- playing ----
  String playUrl(api.MediaKind kind, int id, {int? height, double start = 0, int? audio}) => api.playUrl(
      baseUrl: serverUrl, token: token!, kind: kind, id: id, height: height, startSecs: start, audio: audio);
  Future<List<api.SubtitleInfo>> subtitles(api.MediaKind kind, int id) =>
      api.subtitles(baseUrl: serverUrl, token: token!, kind: kind, id: id);
  Future<List<api.AudioInfo>> audioStreams(api.MediaKind kind, int id) =>
      api.audioStreams(baseUrl: serverUrl, token: token!, kind: kind, id: id);
  /// Saves how far this person got; kept on the device until the server can
  /// be reached if it can't be now.
  Future<void> saveProgressFor(api.MediaKind kind, int id, double position, double? duration) async {
    if (looking) return;
    try {
      await api.saveProgressFor(
          baseUrl: serverUrl, token: token!, kind: kind, id: id, positionSecs: position, durationSecs: duration);
    } catch (_) {
      await Later.keep(this, kind, id, position: position, duration: duration);
      rethrow;
    }
    await Later.drop(this, kind, id);
    unawaited(Later.send(this));
  }

  Future<void> setWatchedFor(api.MediaKind kind, int id, bool watched) async {
    if (looking) throw Exception(onlyLooking);
    try {
      await api.setWatchedFor(baseUrl: serverUrl, token: token!, kind: kind, id: id, watched: watched);
    } catch (_) {
      await Later.keep(this, kind, id, watched: watched);
      rethrow;
    }
    await Later.drop(this, kind, id);
  }

  // ---- this device's playback choices ----
  /// auto, original, 1080, 720 or 480.
  String get quality => _prefs.getString('quality') ?? 'auto';
  set quality(String v) => _prefs.setString('quality', v);
  /// auto, surround or stereo.
  String get audioChoice => _prefs.getString('audio') ?? 'auto';
  set audioChoice(String v) => _prefs.setString('audio', v);
  /// How loud live TV was last on this computer (never 0: a muted channel
  /// comes back with sound next time).
  double get tvVolume => _prefs.getDouble('tv.volume') ?? 100;
  set tvVolume(double v) => _prefs.setDouble('tv.volume', v);
  /// Night mode: quieter bangs, clearer voices. Kept on this device until
  /// it is turned off.
  bool get nightMode => _prefs.getBool('night') ?? false;
  set nightMode(bool v) => _prefs.setBool('night', v);
  /// The audio language each person likes: auto (the film's own), en or sv.
  String get audioLang => _prefs.getString('audiolang.${_user?.id}') ?? 'auto';
  set audioLang(String v) => _prefs.setString('audiolang.${_user?.id}', v);
  /// What was picked in the player last time for a film or a show
  /// (subtitles 'sub', sound 'audio'), so the next episode starts the same.
  String? lastPick(String what, String group) => _prefs.getString('pick.$what.$group');
  void setLastPick(String what, String group, String v) => _prefs.setString('pick.$what.$group', v);
  // ---- "Who's watching?" (shared TVs) ----

  /// People who have used this device, with their sign-in, so switching
  /// back needs no password: [{id, name, token, kid}].
  List<Map<String, dynamic>> get profiles {
    try {
      return (jsonDecode(_prefs.getString('profiles') ?? '[]') as List).cast<Map<String, dynamic>>();
    } catch (_) {
      return [];
    }
  }

  void _saveProfiles(List<Map<String, dynamic>> list) => _prefs.setString('profiles', jsonEncode(list));

  /// Seasonal touches (snow in December…), on by default.
  bool get seasonal => _prefs.getBool('seasonal') ?? true;
  set seasonal(bool v) {
    _prefs.setBool('seasonal', v);
    notifyListeners();
  }

  /// This person's rows of Home, as they were last.
  String? get savedHomeRows => _prefs.getString('home_rows:${user?.id}');
  set savedHomeRows(String? v) => v == null ? _prefs.remove('home_rows:${user?.id}') : _prefs.setString('home_rows:${user?.id}', v);

  /// After three episodes in a row that nobody touched: ask before the next.
  bool get stillWatching => _prefs.getBool('still_watching') ?? true;
  set stillWatching(bool v) => _prefs.setBool('still_watching', v);

  /// Phones: two big posters across in Films and Shows, not three.
  bool get bigPosters => _prefs.getBool('big_posters') ?? false;
  set bigPosters(bool v) {
    _prefs.setBool('big_posters', v);
    notifyListeners();
  }

  /// The big Home picture plays a short silent clip. Off on phones until
  /// turned on (it fetches a few MB per film, maybe over mobile data).
  bool get movingHome => !Device.isTv && !Device.lite && (_prefs.getBool('moving_home') ?? !Device.isPhone);
  set movingHome(bool v) {
    _prefs.setBool('moving_home', v);
    notifyListeners();
  }

  /// Phones: a light tap on presses. TVs: a click on each remote move (off by default).
  bool get haptics => _prefs.getBool('haptics') ?? true;
  set haptics(bool v) => _prefs.setBool('haptics', v);
  /// New versions of the app install themselves (self_update.dart).
  bool get updatesItself => _prefs.getBool('updates_itself') ?? true;
  set updatesItself(bool v) => _prefs.setBool('updates_itself', v);
  bool get clicks => _prefs.getBool('clicks') ?? false;
  set clicks(bool v) => _prefs.setBool('clicks', v);

  /// Google TV: half-watched films and next episodes on the TV's own home
  /// screen.
  bool get tvHome => _prefs.getBool('tv_home') ?? true;
  set tvHome(bool v) => _prefs.setBool('tv_home', v);

  /// Ask who's watching each time the app starts (set per device).
  bool get askWho => _prefs.getBool('ask_who') ?? false;
  set askWho(bool v) => _prefs.setBool('ask_who', v);

  /// This person has an age limit (a kids profile), so the app looks
  /// friendlier.
  bool get isKid => looking ? _own!.kid : profiles.any((p) => p['id'] == user?.id && p['kid'] == true);

  /// Someone else takes over this device: this sign-in then waits for its
  /// person's PIN on the server too (nothing happens without a PIN).
  Future<void> lockSignIn(String t) async {
    try {
      await callServer(this, 'POST', '/api/me/lock', token: t);
    } catch (_) {} // away from the server, or an older one
  }

  /// Everyone this device can switch to: the family (an Admin's device
  /// sees all), plus whoever used it before.
  Future<List<Map<String, dynamic>>> whoCanWatch() async {
    await stopLooking();
    final known = profiles;
    final out = <int, Map<String, dynamic>>{for (final p in known) p['id'] as int: p};
    if (user != null && token != null) {
      out[user!.id] = {...?out[user!.id], 'id': user!.id, 'name': user!.name, 'token': token};
    }
    final keeper = known.where((p) => p['keeper'] == true).firstOrNull ?? (user?.isAdmin == true ? {'token': token} : null);
    if (keeper != null) {
      try {
        final people = await callServer(this, 'GET', '/api/profiles', token: keeper['token'] as String) as List;
        for (final x in people.cast<Map<String, dynamic>>()) {
          out[x['id'] as int] = {...?out[x['id']], ...x};
        }
      } catch (_) {}
    }
    final list = out.values.toList()..sort((a, b) => (a['name'] as String).compareTo(b['name'] as String));
    _saveProfiles([for (final p in list) if (p['token'] != null) p]);
    return list;
  }

  /// A sign-in for [p] on this device: the one kept here if it still works,
  /// else the Admin's device asks the server for one. It may still wait for
  /// its person's PIN ([pinNeeded]).
  Future<String> signInFor(Map<String, dynamic> p) async {
    final kept = p['token'] as String? ?? (p['id'] == user?.id ? token : null);
    if (kept != null) {
      try {
        await callServer(this, 'GET', '/api/me/pin', token: kept);
        return kept;
      } on ServerError catch (e) {
        if (e.status != 401) rethrow;
      }
    }
    final keepers = [
      ...profiles.where((x) => x['keeper'] == true).map((x) => x['token'] as String?),
      if (user?.isAdmin == true) token,
    ].nonNulls;
    if (keepers.isEmpty) throw Exception(tr('Ask the Admin to sign in on this device first.'));
    final api.SignedIn r;
    try {
      r = await api.switchPerson(baseUrl: serverUrl, token: keepers.first, userId: p['id'] as int, device: _device);
    } catch (e) {
      if (e.toString().contains('PIN')) {
        throw Exception(tr('Another Admin has to open their own profile first, or {0} signs in with a password.', [p['name']]));
      }
      rethrow;
    }
    // Kept at once, so asking for the PIN again doesn't make another one.
    final list = profiles..removeWhere((x) => x['id'] == r.user.id);
    list.add({...p, 'id': r.user.id, 'name': r.user.name, 'token': r.token, 'keeper': r.user.isAdmin});
    _saveProfiles(list);
    _nameTold(r.token);
    return r.token;
  }

  /// Does this person have a PIN?
  Future<bool> pinNeeded(String t) async {
    final r = await callServer(this, 'GET', '/api/me/pin', token: t);
    return r is Map && r['set'] == true;
  }

  /// Become the person [t] belongs to (their PIN has been typed). Whoever
  /// was here locks behind them.
  Future<void> becomeProfile(Map<String, dynamic> p, String t) async {
    final u = await api.whoami(baseUrl: serverUrl, token: t);
    final before = token;
    final list = profiles..removeWhere((x) => x['id'] == u.id);
    list.add({...p, 'id': u.id, 'name': u.name, 'token': t, 'keeper': u.isAdmin});
    _saveProfiles(list);
    token = t;
    user = u;
    _speakAs(u.id);
    unawaited(_learnLanguage());
    await _prefs.setString('token', t);
    if (before != null && before != t) unawaited(lockSignIn(before));
    notifyListeners();
  }

  /// This device, for the phone remote (made once, kept).
  String get deviceId {
    var id = _prefs.getString('device_id');
    if (id == null) {
      final r = Random.secure();
      id = List.generate(16, (_) => r.nextInt(16).toRadixString(16)).join();
      _prefs.setString('device_id', id);
    }
    return id;
  }

  bool get autoplayNext => _prefs.getBool('autoplay') ?? true;
  set autoplayNext(bool v) => _prefs.setBool('autoplay', v);
  Future<void> setWatched(int id, bool watched) => looking
      ? Future.error(Exception(onlyLooking))
      : api.setWatched(baseUrl: serverUrl, token: token!, id: id, watched: watched);

  static String get onlyLooking => tr('This is only a preview, nothing is changed or saved.');
}

class SessionScope extends InheritedWidget {
  final Session session;
  const SessionScope({required this.session, required super.child, super.key});

  static Session of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<SessionScope>()!.session;

  static Session? maybeOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<SessionScope>()?.session;

  /// Without listening, for use in initState and callbacks.
  static Session read(BuildContext context) =>
      (context.getElementForInheritedWidgetOfExactType<SessionScope>()!.widget as SessionScope).session;

  @override
  bool updateShouldNotify(SessionScope old) => old.session != session;
}
