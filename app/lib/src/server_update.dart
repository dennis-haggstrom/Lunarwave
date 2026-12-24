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

  String title = 'Changing version';
  String text = 'Starting…';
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
  void signedOut() => _end('The server is back', 'Sign in again to see which version is running.');

  /// The server's newest answer, or null when it gave none.
  void see(Map<String, dynamic>? v, {DateTime? now}) {
    if (done) return;
    final t = now ?? DateTime.now();
    if (v == null) {
      _away ??= t;
      _say(
          t.difference(_away!) > const Duration(minutes: 7)
              ? 'This is taking longer than it should. Look at the Palantíri log in Unraid; Force update there also starts it again.'
              : 'The server is restarting…',
          0.92);
      return;
    }
    _away = null;
    final u = v['update'] as Map;
    final last = v['last'] as Map?;
    final image = v['image'];
    if (u['error'] != null) return _end('Not updated', 'It stopped: ${u['error']}. Nothing was changed.');
    switch (u['phase']) {
      case 'downloading':
        return _say('Downloading version ${u['to']}: ${u['percent']}%', (u['percent'] as num) * 0.008);
      case 'checking':
        return _say('Checking version ${u['to']}…', 0.84);
      case 'restarting':
        return _say('The server is restarting…', 0.9);
    }
    if (v['trying'] == true) return _say('Version $image is running. Making sure it stays up…', 0.96);
    if (last != null && last['at'] != _lastAt) {
      return last['ok'] == true
          ? _end(last['back'] == true ? 'Back on version $image' : 'Updated to version $image', 'Everything is running.')
          : _end('Still on version $image', 'Version ${last['to']} didn’t work here (${last['message']}), so the server went back by itself. Nothing is lost.');
    }
    if (t.difference(_began) > const Duration(minutes: 1)) _end('Version $image is running', 'Nothing else is going on.');
  }
}
