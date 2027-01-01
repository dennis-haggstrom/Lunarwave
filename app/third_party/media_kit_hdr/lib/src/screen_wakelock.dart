import 'package:flutter/foundation.dart';
import 'package:wakelock_plus/wakelock_plus.dart';

/// Keeps the screen on while anything holds it.
///
/// Process-wide by design: a load that supersedes another briefly overlaps it,
/// and the superseded one releasing must not turn the screen off under its
/// replacement. Only the 0 to 1 and 1 to 0 transitions reach the platform.
class ScreenWakelockCounter {
  /// Creates a counter. [toggle] replaces the `wakelock_plus` call, for tests.
  ScreenWakelockCounter({Future<void> Function(bool enable)? toggle})
      : _toggle = toggle ?? _wakelockPlus;

  /// The one the app uses. Tests replace it and restore it in `tearDown`.
  static ScreenWakelockCounter shared = ScreenWakelockCounter();

  static Future<void> _wakelockPlus(bool enable) =>
      WakelockPlus.toggle(enable: enable);

  final Future<void> Function(bool enable) _toggle;
  int _holders = 0;

  /// Whether the screen is being kept on.
  bool get held => _holders > 0;

  /// Adds a holder; the first one turns the wakelock on.
  void acquire() {
    _holders++;
    if (_holders == 1) _set(true);
  }

  /// Removes a holder; the last one turns the wakelock off. A no-op when
  /// nothing holds it.
  void release() {
    if (_holders == 0) return;
    _holders--;
    if (_holders == 0) _set(false);
  }

  /// A refused toggle (web without user activation, a missing plugin) costs
  /// only the screen staying on or going off; it never reaches playback.
  void _set(bool enable) {
    Future.sync(() => _toggle(enable)).catchError((Object e) {
      debugPrint(
          '[media_kit_hdr] wakelock ${enable ? 'on' : 'off'} failed: $e');
    });
  }
}
