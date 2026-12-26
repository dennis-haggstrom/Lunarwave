import 'package:flutter/services.dart';

import 'device.dart';
import 'rust/api/palantiri.dart' show EpisodeInfo, Film, HomeView, MediaKind;
import 'session.dart';
import 'ui/widgets.dart' show sized;

/// "Continue watching" on a Google TV's own home screen (TvHome.kt).
class TvHome {
  static const _channel = MethodChannel('palantiri/device');

  /// Half-watched films and next episodes of whoever uses the app now, in
  /// turns: Home doesn't say which of the two lists was watched last.
  static List<Map<String, Object?>> rows(HomeView h, int person) {
    final films = [for (final f in h.continueWatching.take(8)) _film(f, person)];
    final episodes = [for (final e in h.nextUp.take(8)) _episode(e, person)];
    return [
      for (var i = 0; i < films.length || i < episodes.length; i++) ...[
        if (i < episodes.length) episodes[i],
        if (i < films.length) films[i],
      ],
    ];
  }

  static int _ms(double? secs) => ((secs ?? 0) * 1000).round();
  static String? _picture(String? url) => url == null ? null : sized(url, 640);

  static Map<String, Object?> _film(Film f, int person) => {
        'key': 'movie/${f.id}/$person',
        'title': f.title,
        'story': f.overview,
        'image': _picture(f.backdropUrl ?? f.posterUrl),
        'pos': _ms(f.positionSecs),
        'length': _ms(f.durationSecs ?? (f.runtimeMin ?? 0) * 60.0),
      };

  static Map<String, Object?> _episode(EpisodeInfo e, int person) => {
        'key': 'episode/${e.id}/$person',
        'title': e.showTitle,
        'story': e.overview,
        'image': _picture(e.stillUrl ?? e.backdropUrl),
        'pos': _ms(e.positionSecs),
        'length': _ms(e.durationSecs ?? (e.runtimeMin ?? 0) * 60.0),
        'season': e.season,
        'episode': e.episode,
        'name': e.title,
      };

  static Future<void> show(Session s, HomeView h) async {
    final id = s.user?.id;
    if (!Device.isTv || s.looking || id == null) return;
    await _send(s.tvHome ? rows(h, id) : const []);
  }

  /// Signed out, or switched off in Settings.
  static Future<void> clear() async {
    if (Device.isTv) await _send(const []);
  }

  static Future<void> _send(List<Map<String, Object?>> rows) async {
    try {
      await _channel.invokeMethod<void>('tvHome', rows);
    } catch (_) {} // not a Google TV
  }

  /// What was pressed on the home screen, told once; null for nothing, or
  /// when it belongs to someone else who used this TV.
  static Future<(MediaKind, int)?> opened(Session s) async {
    if (!Device.isTv) return null;
    try {
      return pressed(await _channel.invokeMethod<String>('opened'), s.user?.id);
    } catch (_) {
      return null;
    }
  }

  static (MediaKind, int)? pressed(String? key, int? person) {
    final p = (key ?? '').split('/');
    if (p.length != 3 || person == null || p[2] != '$person') return null;
    final id = int.tryParse(p[1]);
    if (id == null) return null;
    return switch (p[0]) { 'movie' => (MediaKind.movie, id), 'episode' => (MediaKind.episode, id), _ => null };
  }
}
