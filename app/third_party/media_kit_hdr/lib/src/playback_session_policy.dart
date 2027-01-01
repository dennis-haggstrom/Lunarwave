/// The playback rules that hold whichever video output draws the picture:
/// the screen stays on while playing, and playback pauses when the app goes
/// to the background (`AppLifecycleState.paused` or `detached`; desktop
/// minimize reports `hidden`, so playback continues).
///
/// media_kit's `Video` applies both itself, but the mpv surface (iOS 16+,
/// macOS, Windows, Linux) never builds `Video`, so it has neither. An app
/// owns one of these per `Player` and builds `Video` with its own copies off.
library;

import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:media_kit/media_kit.dart';

import 'screen_wakelock.dart';

/// Holds the screen wakelock while a [Player] plays and pauses it on
/// `AppLifecycleState.paused` and `detached` (not on `hidden`, which is what
/// desktop minimize reports). One per player; [dispose] it with the player.
class PlaybackSessionPolicy {
  /// [holdWakelock] false never takes the screen wakelock. [pauseOnBackground]
  /// false never pauses when the app goes to the background. [deferPause]
  /// returns true to hold off a background pause, for example while the app
  /// swaps the player's source; the pause lands once it returns false.
  PlaybackSessionPolicy({
    required Player player,
    bool holdWakelock = true,
    bool pauseOnBackground = true,
    bool Function()? deferPause,
    ScreenWakelockCounter? wakelock,
  })  : _player = player,
        _holdWakelock = holdWakelock,
        _pauseOnBackground = pauseOnBackground,
        _wakelock = wakelock ?? ScreenWakelockCounter.shared,
        _deferPause = deferPause ?? _never {
    _backgrounded = _isBackground(WidgetsBinding.instance.lifecycleState);
    _playing = player.stream.playing.listen(_onPlaying);
    _lifecycle = AppLifecycleListener(onStateChange: handleLifecycle);
    _onPlaying(player.state.playing);
  }

  static bool _never() => false;

  final Player _player;
  final ScreenWakelockCounter _wakelock;
  final bool _holdWakelock;
  final bool _pauseOnBackground;

  /// True while the app defers a background pause, such as a source switch in
  /// flight. A switch plays its replacement and waits for the position to move
  /// past the first value it sees; a pause landing on that value would time
  /// it out. So playback that started in the background is paused on the
  /// first position event after the deferral has ended.
  final bool Function() _deferPause;
  late final StreamSubscription<bool> _playing;
  late final AppLifecycleListener _lifecycle;
  bool _holding = false;
  bool _disposed = false;

  /// Whether the app is in the background now. Playback that starts then (a
  /// load that finishes after the phone locked, a retry, an auto-advance, a
  /// source switch) had no transition left to pause it on, so it is paused
  /// once its position first moves. Not sooner: a source switch waits for
  /// that advance before it lands, and a player paused at its first frame
  /// would time the switch out and end the new source's session.
  bool _backgrounded = false;

  /// Waiting for playback that started in the background to advance.
  StreamSubscription<Duration>? _pauseOnAdvance;

  static bool _isBackground(AppLifecycleState? state) =>
      state == AppLifecycleState.paused || state == AppLifecycleState.detached;

  void _onPlaying(bool playing) {
    if (_disposed || playing == _holding) return;
    if (playing && _backgrounded && _pauseOnBackground) _armPauseOnAdvance();
    if (!playing) _cancelPauseOnAdvance();
    _holding = playing;
    if (!_holdWakelock) return;
    if (playing) {
      _wakelock.acquire();
      debugPrint('[media_kit_hdr] wakelock on');
    } else {
      _wakelock.release();
      debugPrint('[media_kit_hdr] wakelock off');
    }
  }

  /// Pauses on `paused` and `detached`, the states `Video` reacts to.
  /// `inactive` fires for Control Center and call banners, and desktop
  /// minimize reports `hidden`, so neither pauses. Nothing resumes playback.
  ///
  /// `hidden` sits between `inactive` and `paused` in both directions, so it
  /// leaves the background flag as it was.
  void handleLifecycle(AppLifecycleState state) {
    if (_disposed) return;
    if (state == AppLifecycleState.inactive ||
        state == AppLifecycleState.resumed) {
      _backgrounded = false;
      _cancelPauseOnAdvance();
    }
    if (!_isBackground(state)) return;
    _backgrounded = true;
    if (!_pauseOnBackground || !_player.state.playing) return;
    // Mid-switch, the replacement may not have advanced yet: pausing now
    // would stall the switch, so pause once it has landed.
    if (_deferPause()) {
      _armPauseOnAdvance();
    } else {
      _pauseForBackground();
    }
  }

  void _armPauseOnAdvance() {
    _cancelPauseOnAdvance();
    final start = _player.state.position;
    _pauseOnAdvance = _player.stream.position.listen((position) {
      if (position == start || _deferPause()) return;
      _cancelPauseOnAdvance();
      if (_backgrounded && _player.state.playing) _pauseForBackground();
    });
  }

  void _cancelPauseOnAdvance() {
    unawaited(_pauseOnAdvance?.cancel());
    _pauseOnAdvance = null;
  }

  void _pauseForBackground() {
    debugPrint('[media_kit_hdr] paused for background');
    unawaited(_player.pause());
  }

  /// Releases the wakelock and stops listening. Idempotent.
  void dispose() {
    if (_disposed) return;
    _onPlaying(false);
    _disposed = true;
    _cancelPauseOnAdvance();
    unawaited(_playing.cancel());
    _lifecycle.dispose();
  }
}
