import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'device.dart';
import 'rust/api/palantiri.dart';
import 'session.dart';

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
    this.status = 'waiting',
    this.bytes = 0,
    this.total = 0,
    this.path,
  });

  String get key => '$kind-$id';
  bool get done => status == 'done' && path != null;
  bool get failed => status == 'failed';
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
        status: (j['status'] as String?) ?? 'waiting',
        bytes: (j['bytes'] as int?) ?? 0,
        total: (j['total'] as int?) ?? 0,
        path: j['path'] as String?,
      );
}

/// Films and episodes downloaded to watch without the server, on Android
/// phones. Android's download manager does the work (it carries on with
/// the app closed); this keeps the list and asks it how far along it is.
class Downloads extends ChangeNotifier {
  Downloads._();
  static final Downloads instance = Downloads._();
  static const _channel = MethodChannel('palantiri/device');
  static const _prefKey = 'downloads';

  /// Only phones and tablets with Android (TVs stream; computers too).
  static bool get supported => !kIsWeb && defaultTargetPlatform == TargetPlatform.android && !Device.isTv;

  final Map<String, Download> _items = {};
  bool _loaded = false;
  Timer? _poll;

  List<Download> get all => _items.values.toList()..sort((a, b) => b.savedAt.compareTo(a.savedAt));
  List<Download> get ready => all.where((d) => d.done).toList();
  Download? of(String kind, int id) => _items['$kind-$id'];

  Future<void> load() async {
    if (_loaded || !supported) return;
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

  Future<int?> freeSpace() async {
    try {
      return await _channel.invokeMethod<int>('freeSpace');
    } catch (_) {
      return null;
    }
  }

  Future<void> _start(Session s, Download Function(int systemId) make, MediaKind kind, int id, String title) async {
    final url = s.playUrl(kind, id);
    final name = '${kind == MediaKind.movie ? 'film' : 'episode'}-$id-${DateTime.now().millisecondsSinceEpoch}.mkv';
    final sys = await _channel.invokeMethod<int>('download', {'url': url, 'title': title, 'name': name});
    if (sys == null) return;
    final d = make(sys);
    _items[d.key] = d;
    await _save();
    notifyListeners();
    unawaited(refresh());
  }

  Future<void> film(Session s, Film f) => _start(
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
          sizeBytes: f.sizeBytes,
          savedAt: DateTime.now().millisecondsSinceEpoch,
        ),
        MediaKind.movie,
        f.id,
        f.title,
      );

  Future<void> episode(Session s, EpisodeInfo e) => _start(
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
          savedAt: DateTime.now().millisecondsSinceEpoch,
        ),
        MediaKind.episode,
        e.id,
        '${e.showTitle} S${e.season}E${e.episode}',
      );

  final Map<String, double> _positions = {};

  /// Where the person stopped in a downloaded copy (kept on the phone, so
  /// it also works without the server).
  double positionOf(Download d) => _positions[d.key] ?? 0;

  Future<void> setPosition(String kind, int id, double secs) async {
    _positions['$kind-$id'] = secs;
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString('download_positions', jsonEncode(_positions));
  }

  Future<void> remove(Download d) async {
    try {
      await _channel.invokeMethod('removeDownload', {'id': d.systemId});
    } catch (_) {}
    _items.remove(d.key);
    await _save();
    notifyListeners();
  }
}

String gigabytes(int bytes) => bytes >= 1e9 ? '${(bytes / 1e9).toStringAsFixed(1)} GB' : '${(bytes / 1e6).round()} MB';
