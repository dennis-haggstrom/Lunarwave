import 'mine.dart';
import 'session.dart';
import 'words.dart';

/// "14 March", with the year when it isn't this one.
String dayName(DateTime d) {
  final months = [tr('January'), tr('February'), tr('March'), tr('April'), tr('May|full'), tr('June'), tr('July'), tr('August'), tr('September'), tr('October'), tr('November'), tr('December')];
  final day = tr('{0} {1}|day', [d.day, months[d.month - 1]]);
  return d.year == DateTime.now().year ? day : '$day ${d.year}';
}

/// When something that was asked for (or could be) comes out.
class ReleaseDates {
  final DateTime? cinema, digital, starts;
  const ReleaseDates({this.cinema, this.digital, this.starts});

  factory ReleaseDates.fromJson(Map<String, dynamic> j) {
    DateTime? day(String k) => DateTime.tryParse(j[k] as String? ?? '');
    return ReleaseDates(cinema: day('cinema'), digital: day('digital'), starts: day('starts'));
  }

  /// Why there is nothing to watch yet; null when it is out (or not known).
  String? notOut(DateTime today) {
    if (starts != null) return starts!.isAfter(today) ? tr('Not out yet, starts {0}', [dayName(starts!)]) : null;
    if (digital != null) return digital!.isAfter(today) ? tr('Not out yet, digital release {0}', [dayName(digital!)]) : null;
    if (cinema == null) return null;
    if (cinema!.isAfter(today)) return tr('Not out yet, in cinemas {0}', [dayName(cinema!)]);
    // A film that never got a digital date at TMDB isn't in cinemas for ever.
    return today.difference(cinema!).inDays < 270 ? tr('In cinemas only so far') : null;
  }
}

/// An episode or a film that comes out on a day.
class Coming {
  final DateTime date;
  /// episode, digital or cinema.
  final String what;
  final String title;
  final int? season, episode, last, showId;
  final String? episodeTitle, posterUrl;
  final bool requested;

  Coming.fromJson(Map<String, dynamic> j)
      : date = DateTime.parse(j['date'] as String),
        what = j['what'] as String,
        title = j['title'] as String,
        season = j['season'] as int?,
        episode = j['episode'] as int?,
        last = j['last'] as int?,
        showId = j['show_id'] as int?,
        episodeTitle = j['episode_title'] as String?,
        posterUrl = j['poster_url'] as String?,
        requested = j['requested'] == true;

  String get detail => switch (what) {
        'cinema' => tr('In cinemas'),
        'digital' => tr('Digital release'),
        _ => ['S$season E$episode${last == null ? '' : '–$last'}', ?episodeTitle].join(' · '),
      };
}

class ReleaseCalendar {
  final DateTime today;
  final List<Coming> entries;
  final Map<(bool, int), ReleaseDates> _requests;
  ReleaseCalendar.fromJson(Map<String, dynamic> j)
      : today = DateTime.parse(j['today'] as String),
        entries = [for (final e in j['entries'] as List) Coming.fromJson(e as Map<String, dynamic>)],
        _requests = {
          for (final r in (j['requests'] as List).cast<Map<String, dynamic>>())
            (r['kind'] == 'show', r['tmdb_id'] as int): ReleaseDates.fromJson(r),
        };

  /// Why a request isn't here yet: it isn't out.
  String? notOut(bool isShow, int tmdbId) => _requests[(isShow, tmdbId)]?.notOut(today);

  static Future<ReleaseCalendar> load(Session s) async => ReleaseCalendar.fromJson(
      await callServer(s, 'GET', '/api/calendar', timeout: const Duration(seconds: 20)) as Map<String, dynamic>);
}

/// Of something in Discover, before anybody asks for it.
Future<String?> notOutYet(Session s, {required bool isShow, required int tmdbId}) async {
  final j = await callServer(s, 'GET', '/api/release?kind=${isShow ? 'show' : 'movie'}&tmdb_id=$tmdbId', timeout: const Duration(seconds: 20));
  final n = DateTime.now();
  return ReleaseDates.fromJson(j as Map<String, dynamic>).notOut(DateTime(n.year, n.month, n.day));
}
