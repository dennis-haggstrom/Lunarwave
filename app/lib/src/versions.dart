import 'mine.dart';
import 'session.dart';
import 'ui/server_parts.dart' show agoText, sizeText, spanText;
import 'words.dart';

/// Where a converted film or episode is on its way into the library, as the
/// server tells it (versions.rs).
class NewVersion {
  final String kind;
  final int? id;
  final String title;
  final String state;
  final double? percent;
  final double? etaSecs;
  final int? size;
  final int? oldSize;
  final String? convertedAt;
  final String? readyAt;
  final List<String> notes;

  NewVersion.of(Map m)
      : kind = '${m['kind']}',
        id = (m['id'] as num?)?.toInt(),
        title = '${m['title'] ?? ''}',
        state = '${m['state']}',
        percent = (m['percent'] as num?)?.toDouble(),
        etaSecs = (m['eta_secs'] as num?)?.toDouble(),
        size = (m['size'] as num?)?.toInt(),
        oldSize = (m['old_size'] as num?)?.toInt(),
        convertedAt = m['converted_at'] as String?,
        readyAt = m['ready_at'] as String?,
        notes = [for (final n in (m['notes'] as List?) ?? const []) '$n'];

  bool get ready => state == 'ready';
  bool get failed => state == 'failed' || state == 'stuck';

  /// Only the first part of the film is there: it can't be played to the end.
  bool get partial => state == 'copying' || state == 'stuck';

  /// It is on its way, and there is something new to see soon.
  bool get moving => !ready && state != 'failed';

  double? get part => moving && percent != null ? (percent! / 100).clamp(0, 1) : null;

  String get _percent => '${(percent ?? 0).floor()}%';
  String get _size => size == null ? '' : ', ${sizeText(size!)}';

  /// On the film's own page.
  String get headline => switch (state) {
        'waiting' => tr('A new version is waiting to be converted'),
        'converting' => percent == null ? tr('A new version is being converted') : tr('A new version is being converted, {0}', [_percent]),
        'importing' => tr('The new version is converted, but not in the library yet'),
        'copying' => tr('The new version is being copied in, {0}', [_percent]),
        'stuck' => tr('The new version stopped halfway in, at {0}', [_percent]),
        'checking' => tr('The new version is here{0}', [_size]),
        'ready' => tr('This is the new version{0}', [_size]),
        _ => tr('The new version couldn’t be converted'),
      };

  /// What Play gives right now, and what is left.
  String get detail {
    final old = oldSize == null ? null : tr('Play gives you the old one, {0}.', [sizeText(oldSize!)]);
    return [
      ...switch (state) {
        'converting' => [if (etaSecs != null) tr('{0} left.', [spanText(etaSecs!)]), ?old],
        'importing' => [
            kind == 'movie' ? tr('Radarr hasn’t put it in yet.') : tr('Sonarr hasn’t put it in yet.'),
            ?old,
          ],
        'copying' => [tr('Wait with playing it: only the first part is there so far.')],
        'stuck' => [
            tr('Only the first part is there.'),
            kind == 'movie' ? tr('Look in Radarr what happened.') : tr('Look in Sonarr what happened.'),
          ],
        'checking' => [tr('You can play it. Its sound and subtitles are still being checked.')],
        'ready' => [
            if (readyAt != null) tr('Ready {0}.', [agoText(readyAt)]),
            if (notes.isNotEmpty) tr('Not everything could be put right: {0}.', [notes.join(', ')]),
          ],
        'failed' => [if (notes.isNotEmpty) '${notes.first}.', ?old],
        _ => [?old],
      },
    ].join(' ');
  }

  /// In the list of all of them.
  String get line => switch (state) {
        'waiting' => tr('Waiting to be converted'),
        'converting' => [tr('Being converted'), if (percent != null) _percent, if (etaSecs != null) tr('{0} left', [spanText(etaSecs!)])].join(' · '),
        'importing' => [
            kind == 'movie' ? tr('Converted, waiting for Radarr') : tr('Converted, waiting for Sonarr'),
            if (convertedAt != null) agoText(convertedAt),
          ].join(' · '),
        'copying' => '${tr('Being copied in')} · $_percent',
        'stuck' => '${tr('The copying stopped')} · $_percent',
        'checking' => tr('In the library, checking sound and subtitles'),
        'ready' => [tr('Ready'), if (size != null) sizeText(size!), if (readyAt != null) agoText(readyAt), ...notes].join(' · '),
        _ => [tr('Couldn’t be converted'), ...notes].join(' · '),
      };

  static Future<List<NewVersion>> all(Session s) => _ask(s, '');

  static Future<NewVersion?> film(Session s, int id) async => (await _ask(s, '?kind=movie&id=$id')).firstOrNull;

  /// The versions, or nothing from a server that doesn't know them yet.
  static Future<List<NewVersion>> _ask(Session s, String which) async {
    try {
      final r = await callServer(s, 'GET', '/api/versions$which');
      return [for (final m in r as List) NewVersion.of(m as Map)];
    } on ServerError catch (e) {
      if (e.status == 404) return const [];
      rethrow;
    }
  }
}
