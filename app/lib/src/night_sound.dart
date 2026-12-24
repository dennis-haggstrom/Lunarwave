import 'dart:async';
import 'dart:io';

import 'package:media_kit/media_kit.dart';

import 'device.dart';
import 'exo_player.dart';

/// Night mode: quieter bangs and clearer voices, for late evenings.
///
/// Each player does it its own way: mpv on computers with the graph below,
/// Android's own player with NightSound.kt. Players that can't do it
/// themselves (phones, Cast, the web, the Chromecast 4K) ask the server for
/// it with `&night=1`.
class NightSound {
  /// Voices up, effects and rumble down, then a compressor and a limiter.
  /// The same as the server's night_filter (media.rs): change both.
  static const graph = 'aformat=sample_fmts=fltp:channel_layouts=5.1,'
      'pan=stereo|FL=FC+0.55*FL+0.2*FR+0.3*BL|FR=FC+0.55*FR+0.2*FL+0.3*BR,'
      'highpass=f=60,lowshelf=f=140:g=-6,equalizer=f=2800:t=q:w=0.9:g=3.5,'
      'acompressor=threshold=0.022:ratio=4:attack=8:release=280:knee=6:makeup=2.4:detection=rms:link=maximum,'
      'alimiter=limit=0.35:attack=5:release=120:level=disabled';

  /// Turns it on or off in [player], also while something plays. False when
  /// that player can't do it itself.
  static Future<bool> apply(Player player, bool on) async {
    final p = player.platform;
    if (p is ExoPlatformPlayer) {
      await p.night(on);
      return true;
    }
    // media_kit's libmpv for Android has no compressor. (Android's own
    // audio effect works after the volume, so it did less the lower the
    // phone's volume was.)
    if (p is! NativePlayer || Platform.isAndroid) return !on;
    try {
      await p.setProperty('af', on ? 'lavfi=[$graph]' : '');
      return !on || (await p.getProperty('af')).contains('acompressor');
    } catch (_) {
      return !on;
    }
  }

  /// On phones and the Chromecast 4K the server makes it: the picture as it
  /// is (or converted, when it is anyway) with night mode in the sound.
  static bool get byServer =>
      const bool.fromEnvironment('PALANTIRI_FORCE_PHONE') || (Platform.isAndroid && !Device.useExo);

  /// Dolby sound goes to the TV untouched, so night mode can't reach it
  /// there: the server turns it into AAC first.
  static bool untouched(String? codec) {
    final c = (codec ?? '').toLowerCase().replaceAll('-', '');
    return c.contains('ac3') || c.contains('ec3');
  }
}
