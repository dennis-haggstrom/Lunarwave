import 'dart:async';
import 'dart:math' show max;

import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart';

import 'problems.dart';
import 'words.dart';

/// Starts a stream again when the connection was lost: at once, then with
/// longer and longer pauses. The players show [note] over the picture.
class Reconnect {
  /// Opens the stream again.
  final FutureOr<void> Function() open;
  final String gone;
  Reconnect({required this.open, required this.gone});

  static const _waits = [1, 2, 4, 8, 15, 30];
  static const _patience = Duration(minutes: 10);

  /// What to tell the person; null while all is well.
  final note = ValueNotifier<String?>(null);
  int _tries = 0;
  DateTime? _since;
  Timer? _next;

  bool get busy => _since != null;
  int get tries => _tries;

  void lost() {
    if (_next?.isActive ?? false) return;
    final since = _since ??= DateTime.now();
    if (DateTime.now().difference(since) > _patience) {
      note.value = gone;
      return;
    }
    note.value = tr('Reconnecting…');
    final wait = _waits[_tries.clamp(0, _waits.length - 1)];
    _tries++;
    _next = Timer(Duration(seconds: wait), () => open());
  }

  /// It plays again, or something else was picked.
  void fine() {
    _next?.cancel();
    if (_since == null) return;
    _since = null;
    _tries = 0;
    note.value = null;
  }

  /// No use trying again.
  void stop(String why) {
    _next?.cancel();
    _since ??= DateTime.now();
    note.value = why;
  }

  void dispose() {
    _next?.cancel();
    note.dispose();
  }
}

/// Did the stream stop before its end? [length] is exact for a file played
/// as it is; for a converted one it may be the film's official length, which
/// is often some minutes off.
bool cutOff(double position, double? length, {required bool exact}) {
  if (length == null || length <= 0) return false;
  return exact ? position < length - 30 : position < length * 0.9;
}

/// Watches a player for a picture that stands still although it should
/// play: a connection that hangs says nothing by itself.
class StallWatch {
  final Player player;
  final VoidCallback onStall;
  /// How long it may stand still, once it has played or before that.
  final Duration Function(bool played) patience;
  StallWatch(this.player, {required this.onStall, required this.patience}) {
    _timer = Timer.periodic(const Duration(seconds: 1), (_) => check());
  }

  late final Timer _timer;
  Duration _last = Duration.zero;
  int _still = 0;

  /// The picture has moved since the last [reset].
  bool played = false;

  /// Another stream was opened: count from here.
  void reset() {
    _still = 0;
    _last = Duration.zero;
    played = false;
  }

  void check() {
    final s = player.state;
    final by = s.position - _last;
    if (by != Duration.zero) {
      // Not the leap to where a stream starts.
      if (by > Duration.zero && by < const Duration(seconds: 4)) played = true;
      _last = s.position;
      _still = 0;
      return;
    }
    // Paused by the person, or at its end.
    if (!s.playing || !s.buffering) {
      _still = 0;
      return;
    }
    if (++_still < patience(played).inSeconds) return;
    _still = 0;
    onStall();
  }

  void dispose() => _timer.cancel();
}

/// How far a live picture is behind: the time that went by while it stood
/// still (a slow network, a pause). Opening the channel again is live.
class LiveDelay {
  /// Seconds behind, or null before the picture has started. A few seconds
  /// happen to every stream and count as live.
  final behind = ValueNotifier<int?>(null);
  static const _slack = 4;
  double _secs = 0;
  Duration? _last;

  void reset() {
    _secs = 0;
    _last = null;
    behind.value = null;
  }

  /// [passed] of real time since the last tick, and where the player is now.
  void tick(Duration passed, Duration position) {
    final last = _last;
    if (last == null) {
      if (position > Duration.zero) {
        _last = position;
        behind.value = 0;
      }
      return;
    }
    _last = position;
    final moved = position - last;
    // The channel's own clock jumped (it does between programmes).
    if (moved < Duration.zero || moved > passed + const Duration(seconds: 5)) return;
    _secs = max(0, _secs + (passed - moved).inMilliseconds / 1000);
    behind.value = _secs < _slack ? 0 : _secs.round();
  }

  void dispose() => behind.dispose();
}

/// What went wrong in a player, which the person only sees as a pause (or
/// not at all): written down for the Admin under App problems, once per
/// film or channel, and the same trouble once per run of the app.
class PlayerTrouble {
  static final Set<String> _told = {};
  final List<String> _lines = [];

  void add(String line) {
    // Addresses carry a key that plays: not for the log.
    final clean = line.replaceAll(RegExp(r'\?\S+'), '').trim();
    if (clean.isEmpty || _lines.contains(clean) || _lines.length >= 12) return;
    _lines.add(clean);
  }

  /// When the player closes. [what] is e.g. "player: film".
  void tell(String what, String about) {
    final fresh = _lines.where((l) => _told.length < 200 && _told.add(l)).toList();
    if (fresh.isNotEmpty) Problems.note(what, '$about\n${_lines.join('\n')}');
    _lines.clear();
  }
}

/// "Reconnecting…" over the picture.
class ReconnectNote extends StatelessWidget {
  final Reconnect link;
  const ReconnectNote(this.link, {super.key});

  @override
  Widget build(BuildContext context) => IgnorePointer(
        child: ValueListenableBuilder<String?>(
          valueListenable: link.note,
          builder: (context, note, _) => note == null
              ? const SizedBox.shrink()
              : Center(
                  child: Container(
                    margin: const EdgeInsets.symmetric(horizontal: 24),
                    padding: const EdgeInsets.symmetric(horizontal: 22, vertical: 14),
                    decoration: BoxDecoration(color: const Color(0xCC000000), borderRadius: BorderRadius.circular(18)),
                    child: Text(note, textAlign: TextAlign.center, style: const TextStyle(fontSize: 15, color: Colors.white)),
                  ),
                ),
        ),
      );
}
