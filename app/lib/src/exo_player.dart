import 'dart:async';

import 'package:flutter/services.dart';
import 'package:media_kit/media_kit.dart';

import 'rust/api/palantiri.dart' show SubtitleInfo;

/// media_kit's Player on top of Android's own player (ExoEngine.kt), for
/// Google TV. The Lunarwave player page keeps all of its controls; only the
/// decoding and the picture move to Android: HDR10 reaches the TV, odd
/// picture sizes are cropped right, and Blu-ray subtitles are drawn
/// natively. The picture sits behind the app, so the player page leaves
/// the video area see-through (see [ExoPlatformPlayer.active]).
class ExoPlatformPlayer extends PlatformPlayer {
  /// How far off (seconds) the next jump may land to hit a key picture.
  double slack = 0;

  /// Plays TV channels: streams without an end, joined in the middle.
  final bool live;

  /// This device can't play the sound of the channel at this address.
  void Function(String url)? onNoSound;

  /// The picture stood still while it played, and was started anew.
  void Function(double secs)? onStill;

  /// The decoder that shows the picture; null until it has started.
  String? decoder;

  /// The film is in Dolby Vision, and whether [decoder] shows it that way.
  bool vision = false, visionOn = false;

  /// A film in Dolby Vision was started without it.
  void Function(String decoder)? onNoVision;

  /// A subtitle file to open the next film with. Added afterwards, the film
  /// has to be opened anew, and the picture with it.
  SubtitleInfo? openWith;

  static Map<String, Object?> _with(SubtitleInfo? s) =>
      s == null ? const {} : {'sub': s.url, 'subLang': s.language, 'subFormat': s.format};

  ExoPlatformPlayer({this.live = false}) : super(configuration: const PlayerConfiguration()) {
    _listening ??= _events.receiveBroadcastStream().listen((e) => _current?._onEvent(e), onError: (_) {});
    completer.complete();
  }

  static const _ch = MethodChannel('palantiri/exo');
  static const _events = EventChannel('palantiri/exo/events');

  /// True while a film is open in Android's player (the page then draws
  /// no picture of its own).
  static bool active = false;

  /// There is one Android player for the whole app; it belongs to whoever
  /// opened a film last. A page that is closing must not stop, or stop
  /// listening for, the next episode that already plays.
  static ExoPlatformPlayer? _current;
  static StreamSubscription? _listening;
  bool _disposed = false;

  void _onEvent(dynamic e) {
    if (_disposed || e is! Map) return;
    var s = state;
    if (e['pos'] is num) {
      final pos = Duration(milliseconds: (e['pos'] as num).toInt());
      final dur = Duration(milliseconds: ((e['dur'] as num?) ?? 0).toInt());
      final buf = Duration(milliseconds: ((e['buf'] as num?) ?? 0).toInt());
      s = s.copyWith(position: pos, duration: dur, buffer: buf);
      positionController.add(pos);
      if (dur > Duration.zero) durationController.add(dur);
      bufferController.add(buf);
    }
    if (e['playing'] is bool) {
      s = s.copyWith(playing: e['playing'] as bool);
      playingController.add(s.playing);
    }
    if (e['buffering'] is bool) {
      s = s.copyWith(buffering: e['buffering'] as bool);
      bufferingController.add(s.buffering);
    }
    if (e['ended'] is bool) {
      s = s.copyWith(completed: e['ended'] as bool);
      completedController.add(s.completed);
    }
    if (e['w'] is num) {
      s = s.copyWith(width: (e['w'] as num).toInt(), height: (e['h'] as num?)?.toInt());
      widthController.add(s.width);
      heightController.add(s.height);
    }
    if (e['audio'] is List) {
      AudioTrack a(Map m) => AudioTrack(m['id'] as String, m['title'] as String?, m['lang'] as String?,
          codec: m['codec'] as String?, channelscount: (m['channels'] as num?)?.toInt());
      SubtitleTrack t(Map m) => SubtitleTrack(m['id'] as String, m['title'] as String?, m['lang'] as String?,
          codec: m['picture'] == true ? 'hdmv_pgs_subtitle' : m['codec'] as String?,
          image: m['picture'] == true, isDefault: m['forced'] == true ? false : null);
      final audio = [for (final m in (e['audio'] as List).cast<Map>()) a(m)];
      final text = [for (final m in (e['text'] as List).cast<Map>()) t(m)];
      final tracks = Tracks(
        video: const [VideoTrack('auto', null, null)],
        // Same shape as mpv's list: 'auto' and 'no' first.
        audio: [AudioTrack.auto(), AudioTrack.no(), ...audio],
        subtitle: [SubtitleTrack.auto(), SubtitleTrack.no(), ...text],
      );
      final selA = audio.where((x) => x.id == e['selAudio']).firstOrNull ?? AudioTrack.auto();
      final selT = text.where((x) => x.id == e['selText']).firstOrNull ?? SubtitleTrack.no();
      s = s.copyWith(tracks: tracks, track: Track(audio: selA, subtitle: selT));
      tracksController.add(tracks);
      trackController.add(s.track);
    }
    if (e['noSound'] is String) onNoSound?.call(e['noSound'] as String);
    if (e['still'] is num) onStill?.call((e['still'] as num) / 1000);
    if (e['decoder'] is String) {
      decoder = e['decoder'] as String;
      vision = e['vision'] == true;
      visionOn = e['visionOn'] == true;
      if (vision && !visionOn) onNoVision?.call(decoder!);
    }
    if (e['error'] is String) errorController.add(e['error'] as String);
    state = s;
  }

  Future<void> _call(String m, [Map<String, Object?>? args]) async {
    if (_disposed || !identical(_current, this)) return;
    try {
      await _ch.invokeMethod(m, args);
    } catch (_) {}
  }

  @override
  Future<void> open(Playable playable, {bool play = true}) async {
    if (playable is! Media || _disposed) return;
    active = true;
    _current = this;
    state = state.copyWith(completed: false, position: Duration.zero, playing: play);
    final sub = openWith;
    openWith = null;
    await _call('open', {'url': playable.uri, 'startMs': playable.start?.inMilliseconds ?? 0, 'play': play, 'live': live, ..._with(sub)});
  }

  /// Loads a film without showing it. [open] with the same film and start
  /// then plays at once. Does nothing while another film is open.
  Future<void> prepare(String url, Duration start, {SubtitleInfo? sub}) async {
    if (_disposed || active || (_current != null && !identical(_current, this))) return;
    _current = this;
    await _call('prepare', {'url': url, 'startMs': start.inMilliseconds, ..._with(sub)});
  }

  /// Drops what [prepare] loaded.
  Future<void> letGo() async {
    if (active || !identical(_current, this)) return;
    await _call('stop');
    if (!active && identical(_current, this)) _current = null;
  }

  @override
  Future<void> play() => _call('play');

  @override
  Future<void> pause() => _call('pause');

  @override
  Future<void> playOrPause() => state.playing ? pause() : play();

  @override
  Future<void> seek(Duration duration) async {
    state = state.copyWith(position: duration);
    positionController.add(duration);
    await _call('seek', {'ms': duration.inMilliseconds, 'slackMs': (slack * 1000).round()});
  }

  @override
  Future<void> stop() async {
    if (identical(_current, this)) active = false;
    await _call('stop');
  }

  @override
  Future<void> setVolume(double volume) async {
    state = state.copyWith(volume: volume);
    volumeController.add(volume);
    await _call('volume', {'v': volume});
  }

  /// Night mode (NightSound.kt). It stays set in Android's player, so it is
  /// told whichever way it is each time a film starts.
  Future<void> night(bool on) async {
    if (_disposed) return;
    try {
      await _ch.invokeMethod('night', {'on': on});
    } catch (_) {}
  }

  @override
  Future<void> setRate(double rate) async {
    if (_disposed) return;
    state = state.copyWith(rate: rate);
    rateController.add(rate);
    // It stays set in Android's player: told each time a film starts.
    try {
      await _ch.invokeMethod('rate', {'v': rate});
    } catch (_) {}
  }

  @override
  Future<void> setAudioTrack(AudioTrack track) async {
    if (track.id == 'auto' || track.id == 'no') return;
    await _call('audio', {'id': track.id});
  }

  /// A file from the server (side subtitles) is added to the film and shown;
  /// 'no' turns subtitles off.
  @override
  Future<void> setSubtitleTrack(SubtitleTrack track) async {
    if (track.uri) {
      // "…#fmt=vtt": the format, which the server's address doesn't show.
      final hash = track.id.indexOf('#fmt=');
      final u = hash < 0 ? track.id : track.id.substring(0, hash);
      final f = hash < 0 ? 'srt' : track.id.substring(hash + 5);
      await _call('addSub', {'url': u, 'lang': track.language, 'format': f});
      return;
    }
    await _call('text', {'id': track.id == 'auto' ? null : track.id});
  }

  @override
  Future<void> dispose() async {
    if (_disposed) return;
    if (identical(_current, this)) {
      active = false;
      await _call('stop');
      if (!active && identical(_current, this)) _current = null;
    }
    _disposed = true;
    await super.dispose();
  }
}
