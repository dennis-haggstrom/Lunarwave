import 'words.dart';

/// Follows a change of the server's version, from the download until the
/// server is back, whichever version that is. The words match the web page.
class UpdateWatch {
  UpdateWatch(Map<String, dynamic> before, {DateTime? now})
      : _lastAt = _at(before),
        _began = now ?? DateTime.now() {
    // Opened in the middle of one: say so straight away. (Otherwise what it
    // says is about an earlier try.)
    if (busy(before)) see(before, now: _began);
  }

  final String? _lastAt;
  final DateTime _began;
  DateTime? _away;

  String title = tr('Changing version');
  String text = tr('Starting…');
  double progress = 0;
  bool done = false;

  static String? _at(Map<String, dynamic> v) => (v['last'] as Map?)?['at'] as String?;

  /// The server is changing its version right now.
  static bool busy(Map<String, dynamic> v) => ((v['update'] as Map?)?['phase'] ?? '') != '' || v['trying'] == true;

  void _say(String t, double p) {
    text = t;
    progress = p;
  }

  void _end(String head, String t) {
    title = head;
    _say(t, 1);
    done = true;
  }

  /// The sign-in is newer than the database that was put back.
  void signedOut() => _end(tr('The server is back'), tr('Sign in again to see which version is running.'));

  /// The server's newest answer, or null when it gave none.
  void see(Map<String, dynamic>? v, {DateTime? now}) {
    if (done) return;
    final t = now ?? DateTime.now();
    if (v == null) {
      _away ??= t;
      _say(
          t.difference(_away!) > const Duration(minutes: 7)
              ? tr('This is taking longer than it should. Look at the Lunarwave log in Unraid; Force update there also starts it again.')
              : tr('The server is restarting…'),
          0.92);
      return;
    }
    _away = null;
    final u = v['update'] as Map;
    final last = v['last'] as Map?;
    final image = v['image'];
    if (u['error'] != null) return _end(tr('Not updated'), tr('It stopped: {0}. Nothing was changed.', [u['error']]));
    switch (u['phase']) {
      case 'downloading':
        return _say(tr('Downloading version {0}: {1}%', [u['to'], u['percent']]), (u['percent'] as num) * 0.008);
      case 'checking':
        return _say(tr('Checking version {0}…', [u['to']]), 0.84);
      case 'restarting':
        return _say(tr('The server is restarting…'), 0.9);
    }
    if (v['trying'] == true) return _say(tr('Version {0} is running. Making sure it stays up…', [image]), 0.96);
    if (last != null && last['at'] != _lastAt) {
      return last['ok'] == true
          ? _end(last['back'] == true ? tr('Back on version {0}', [image]) : tr('Updated to version {0}', [image]), tr('Everything is running.'))
          : _end(tr('Still on version {0}', [image]), tr('Version {0} didn’t work here ({1}), so the server went back by itself. Nothing is lost.', [last['to'], last['message']]));
    }
    if (t.difference(_began) > const Duration(minutes: 1)) _end(tr('Version {0} is running', [image]), tr('Nothing else is going on.'));
  }
}
