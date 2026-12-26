import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'device.dart';
import 'mine.dart';
import 'rust/api/palantiri.dart';
import 'session.dart';
import 'words.dart';

/// One film or episode kept on the phone.
class Download {
  final String kind; // movie / episode
  final int id;
  final String title;
  final String? subtitle;
  final String? posterUrl;
  final String? backdropUrl;
  final double? lengthSecs;
  final int systemId;
  final int sizeBytes;
  final int savedAt;
  /// Whose it is (user ids). The same film for two people is one file.
  final Set<int> owners;
  /// The 1080p copy the server makes for phones, not the file itself.
  final bool small;
  // From Android's download manager, refreshed while it runs.
  String status;
  int bytes;
  int total;
  String? path;

  Download({
    required this.kind,
    required this.id,
    required this.title,
    this.subtitle,
    this.posterUrl,
    this.backdropUrl,
    this.lengthSecs,
    required this.systemId,
    this.sizeBytes = 0,
    required this.savedAt,
    required this.owners,
    this.small = false,
    this.status = 'waiting',
    this.bytes = 0,
    this.total = 0,
    this.path,
  });

  String get key => '$kind-$id';
  bool get done => status == 'done' && path != null;
  bool get failed => status == 'failed';
  /// The server is still making the smaller copy (or this waits its turn).
  bool get beingMade => small && bytes == 0 && !done && !failed;
  double? get progress => total > 0 ? bytes / total : null;
  MediaKind get mediaKind => kind == 'movie' ? MediaKind.movie : MediaKind.episode;

  Map<String, Object?> toJson() => {
        'kind': kind,
        'id': id,
        'title': title,
        'subtitle': subtitle,
        'poster': posterUrl,
        'backdrop': backdropUrl,
        'length': lengthSecs,
        'system': systemId,
        'size': sizeBytes,
        'at': savedAt,
        'owners': owners.toList(),
        'small': small,
        'status': status,
        'bytes': bytes,
        'total': total,
        'path': path,
      };

  static Download fromJson(Map<String, Object?> j) => Download(
        kind: j['kind'] as String,
        id: j['id'] as int,
        title: j['title'] as String,
        subtitle: j['subtitle'] as String?,
        posterUrl: j['poster'] as String?,
        backdropUrl: j['backdrop'] as String?,
        lengthSecs: (j['length'] as num?)?.toDouble(),
        systemId: j['system'] as int,
        sizeBytes: (j['size'] as int?) ?? 0,
        savedAt: (j['at'] as int?) ?? 0,
        owners: {...?(j['owners'] as List?)?.cast<int>()},
        small: j['small'] == true,
        status: (j['status'] as String?) ?? 'waiting',
        bytes: (j['bytes'] as int?) ?? 0,
        total: (j['total'] as int?) ?? 0,
        path: j['path'] as String?,
      );
}

/// Films and episodes downloaded to watch without the server, on Android
/// phones. Android's download manager does the work (it carries on with
/// the app closed); this keeps the list and asks it how far along it is.
/// Everyone who uses the phone sees only their own.
class Downloads extends ChangeNotifier {
  Downloads._();
  static final Downloads instance = Downloads._();
  static const _channel = MethodChannel('palantiri/device');
  static const _prefKey = 'downloads';

  /// Only phones and tablets with Android (TVs stream; computers too).
  static bool get supported => !kIsWeb && defaultTargetPlatform == TargetPlatform.android && !Device.isTv;

  final Map<String, Download> _items = {};
  Session? _session;
  bool _loaded = false;
  Timer? _poll;

  int? get _me => _session?.user?.id;
  bool _mine(Download d) => d.owners.contains(_me);

  /// The ones of whoever is watching now.
  List<Download> get all => _items.values.where(_mine).toList()..sort((a, b) => b.savedAt.compareTo(a.savedAt));
  List<Download> get ready => all.where((d) => d.done).toList();
  Download? of(String kind, int id) {
    final d = _items['$kind-$id'];
    return d != null && _mine(d) ? d : null;
  }

  /// The file is here already, whoever has it: no room needed for it.
  bool has(String kind, int id) => _items['$kind-$id']?.failed == false;

  static int _room(Iterable<Download> l) => l.fold(0, (a, d) => a + (d.total > 0 ? d.total : d.sizeBytes));

  /// What other people's downloads take up. Never which ones they are.
  int get othersBytes => _room(_items.values.where((d) => !_mine(d)));

  /// Those of people who are no longer signed in on this phone.
  List<Download> get _left {
    final here = {_me, for (final p in _session?.profiles ?? const <Map<String, dynamic>>[]) p['id'] as int?};
    return _items.values.where((d) => !d.owners.any(here.contains)).toList();
  }

  int get leftBytes => _room(_left);

  Future<void> removeLeft() async {
    for (final d in _left) {
      await _delete(d);
    }
    await _save();
    notifyListeners();
  }

  /// Downloads from before they were kept per person: nobody knows whose
  /// they are, so they go to the grown-ups on this phone. A child only gets
  /// them when nobody else uses it.
  static Set<int> firstOwners(List<Map<String, dynamic>> profiles, int? me) {
    final adults = {for (final p in profiles) if (p['kid'] != true) p['id'] as int};
    return adults.isNotEmpty ? adults : {for (final p in profiles) p['id'] as int, ?me};
  }

  Future<void> load(Session s) async {
    _session = s;
    if (_loaded) return notifyListeners();
    if (!supported) return;
    _loaded = true;
    final prefs = await SharedPreferences.getInstance();
    final pos = prefs.getString('download_positions');
    if (pos != null) {
      _positions.addAll((jsonDecode(pos) as Map).map((k, v) => MapEntry(k as String, (v as num).toDouble())));
    }
    final raw = prefs.getString(_prefKey);
    if (raw != null) {
      for (final j in (jsonDecode(raw) as List).cast<Map<String, Object?>>()) {
        final d = Download.fromJson(j);
        if (!j.containsKey('owners')) {
          d.owners.addAll(firstOwners(s.profiles, s.user?.id));
          final at = _positions.remove(d.key);
          if (at != null) _positions.addAll({for (final o in d.owners) '$o:${d.key}': at});
        }
        _items[d.key] = d;
      }
    }
    await refresh();
  }

  Future<void> _save() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_prefKey, jsonEncode([for (final d in _items.values) d.toJson()]));
  }

  /// Asks Android how the downloads are doing; keeps asking while any runs.
  Future<void> refresh() async {
    if (!supported || _items.isEmpty) return;
    try {
      final list = await _channel.invokeListMethod<Map>('downloads', {'ids': [for (final d in _items.values) d.systemId]});
      final byId = {for (final m in list ?? const <Map>[]) (m['id'] as num).toInt(): m};
      for (final d in _items.values) {
        final m = byId[d.systemId];
        if (m == null) {
          // Android forgot it (cleared by the person): drop it unless done.
          if (!d.done) d.status = 'failed';
          continue;
        }
        d.status = m['status'] as String;
        d.bytes = (m['bytes'] as num).toInt();
        d.total = (m['total'] as num).toInt();
        d.path = m['path'] as String? ?? d.path;
      }
      await _save();
      notifyListeners();
    } catch (_) {}
    final busy = _items.values.any((d) => !d.done && !d.failed);
    _poll?.cancel();
    if (busy) _poll = Timer(const Duration(seconds: 2), refresh);
  }

  /// How big a film, or each episode of a show, is: the file itself, and
  /// about how big a smaller copy gets (null: not offered).
  static Future<Map<int, (int, int?)>> sizes(Session s, {int? film, int? show}) async {
    try {
      final l = await callServer(s, 'GET', '/api/sizes?${film != null ? 'movie=$film' : 'show=$show'}') as List;
      return {for (final x in l.cast<Map<String, dynamic>>()) x['id'] as int: ((x['bytes'] as num).toInt(), (x['small'] as num?)?.toInt())};
    } catch (_) {
      return const {}; // an older server
    }
  }

  Future<int?> freeSpace() async {
    try {
      return await _channel.invokeMethod<int>('freeSpace');
    } catch (_) {
      return null;
    }
  }

  Future<void> _start(Session s, Download Function(int systemId) make, MediaKind kind, int id, String title, {required bool small}) async {
    if (s.looking) throw Exception(Session.onlyLooking);
    _session = s;
    final key = '${kind == MediaKind.movie ? 'movie' : 'episode'}-$id';
    final there = _items[key];
    if (there != null && !there.failed) {
      // Someone else here has it: the same file, now for both.
      there.owners.add(_me!);
      await _save();
      return notifyListeners();
    }
    if (there != null) await _delete(there);
    // The server answers "come back later" until the copy is made, and
    // Android's download manager does come back by itself.
    final url = small ? s.playUrl(kind, id).replaceFirst('/stream', '/small') : s.playUrl(kind, id);
    final name = '${kind == MediaKind.movie ? 'film' : 'episode'}-$id-${DateTime.now().millisecondsSinceEpoch}.mkv';
    final sys = await _channel.invokeMethod<int>('download', {'url': url, 'title': title, 'name': name});
    if (sys == null) return;
    final d = make(sys);
    d.owners.addAll(there?.owners ?? const {});
    _items[d.key] = d;
    await _save();
    notifyListeners();
    unawaited(refresh());
  }

  Future<void> film(Session s, Film f, {bool small = false, int? bytes}) => _start(
        s,
        (sys) => Download(
          kind: 'movie',
          id: f.id,
          title: f.title,
          subtitle: f.year?.toString(),
          posterUrl: f.posterUrl,
          backdropUrl: f.backdropUrl,
          lengthSecs: f.durationSecs ?? (f.runtimeMin == null ? null : f.runtimeMin! * 60.0),
          systemId: sys,
          sizeBytes: bytes ?? f.sizeBytes,
          small: small,
          savedAt: DateTime.now().millisecondsSinceEpoch,
          owners: {s.user!.id},
        ),
        MediaKind.movie,
        f.id,
        f.title,
        small: small,
      );

  Future<void> episode(Session s, EpisodeInfo e, {bool small = false, int? bytes}) => _start(
        s,
        (sys) => Download(
          kind: 'episode',
          id: e.id,
          title: e.showTitle,
          subtitle: 'S${e.season} · E${e.episode}${e.title == null ? '' : '  ${e.title}'}',
          posterUrl: e.stillUrl,
          backdropUrl: e.backdropUrl,
          lengthSecs: e.durationSecs ?? (e.runtimeMin == null ? null : e.runtimeMin! * 60.0),
          systemId: sys,
          sizeBytes: bytes ?? 0,
          small: small,
          savedAt: DateTime.now().millisecondsSinceEpoch,
          owners: {s.user!.id},
        ),
        MediaKind.episode,
        e.id,
        '${e.showTitle} S${e.season}E${e.episode}',
        small: small,
      );

  final Map<String, double> _positions = {};

  /// Where the person stopped in a downloaded copy (kept on the phone, so
  /// it also works without the server).
  double positionOf(Download d) => _positions['$_me:${d.key}'] ?? 0;

  Future<void> setPosition(String kind, int id, double secs) async {
    if (_session?.looking ?? false) return;
    _positions['$_me:$kind-$id'] = secs;
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString('download_positions', jsonEncode(_positions));
  }

  /// Off this person's list; the file goes when nobody else has it.
  Future<void> remove(Download d) async {
    if (_session?.looking ?? false) throw Exception(Session.onlyLooking);
    d.owners.remove(_me);
    if (d.owners.isEmpty) await _delete(d);
    await _save();
    notifyListeners();
  }

  Future<void> _delete(Download d) async {
    try {
      await _channel.invokeMethod('removeDownload', {'id': d.systemId});
    } catch (_) {}
    _items.remove(d.key);
    _positions.removeWhere((k, _) => k.endsWith(':${d.key}'));
  }
}

String gigabytes(int bytes) => bytes >= 1e9 ? '${decimal(bytes / 1e9)} GB' : '${(bytes / 1e6).round()} MB';
