import 'dart:async';
import 'dart:io' show Platform;

import 'package:flutter/foundation.dart';
import 'package:flutter_chrome_cast/flutter_chrome_cast.dart';
import 'package:material_ui/material_ui.dart';

import 'device.dart';
import 'languages.dart';
import 'rust/api/palantiri.dart';
import 'session.dart';
import 'ui/player.dart';
import 'ui/theme.dart';
import 'ui/widgets.dart';

/// Google Cast from phones and tablets: the film plays on a Chromecast or a
/// Google TV with Google's own player (the Default Media Receiver). The
/// server converts it to H.264 + AAC in MP4, which every Cast device plays;
/// seeking restarts the conversion at the new point, like the app's own
/// player does on a converted stream.
class Cast {
  Cast._();

  static bool _started = false;

  /// Phones and tablets on Android. TVs are what we cast to, not from.
  static bool get supported => !kIsWeb && Platform.isAndroid && !Device.isTv;

  static Future<void> init() async {
    if (!supported || _started) return;
    try {
      await GoogleCastContext.instance.setSharedInstanceWithOptions(GoogleCastOptionsAndroid(
        appId: GoogleCastDiscoveryCriteria.kDefaultApplicationId,
      ));
      _started = true;
      await GoogleCastDiscoveryManager.instance.startDiscovery();
    } catch (e) {
      debugPrint('Cast: $e');
    }
  }

  /// A Cast device is connected: Play sends the film there.
  static bool get connected =>
      _started && GoogleCastSessionManager.instance.connectionState == GoogleCastConnectState.connected;

  static String get deviceName => GoogleCastSessionManager.instance.currentSession?.device?.friendlyName ?? 'the TV';
}

/// The Cast icon: lists the Chromecasts and Google TVs on the Wi-Fi, or
/// stops casting. Shows nothing where casting isn't possible.
class CastButton extends StatelessWidget {
  final bool filled;
  const CastButton({this.filled = false, super.key});

  @override
  Widget build(BuildContext context) {
    if (!Cast.supported) return const SizedBox.shrink();
    return StreamBuilder<GoogleCastSession?>(
      stream: GoogleCastSessionManager.instance.currentSessionStream,
      builder: (context, _) {
        final on = Cast.connected;
        final icon = Icon(on ? Icons.cast_connected_rounded : Icons.cast_rounded, color: on ? Pal.ember : Colors.white);
        return filled
            ? IconButton.filledTonal(
                tooltip: 'Cast',
                onPressed: () => showCastPicker(context),
                style: IconButton.styleFrom(backgroundColor: Pal.glassHigh),
                icon: icon,
              )
            : IconButton(tooltip: 'Cast', onPressed: () => showCastPicker(context), icon: icon);
      },
    );
  }
}

Future<void> showCastPicker(BuildContext context) async {
  await Cast.init();
  try {
    await GoogleCastDiscoveryManager.instance.startDiscovery(activeScan: true);
  } catch (_) {}
  if (!context.mounted) return;
  await showModalBottomSheet<void>(
    context: context,
    backgroundColor: const Color(0xF0141416),
    showDragHandle: true,
    builder: (sheet) => SafeArea(
      child: StreamBuilder<List<GoogleCastDevice>>(
        stream: GoogleCastDiscoveryManager.instance.devicesStream,
        initialData: GoogleCastDiscoveryManager.instance.devices,
        builder: (context, snap) {
          final devices = snap.data ?? const <GoogleCastDevice>[];
          final current = GoogleCastSessionManager.instance.currentSession?.device;
          return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
            const Padding(
              padding: EdgeInsets.fromLTRB(24, 0, 24, 8),
              child: Text('Cast to', style: TextStyle(fontSize: 20, fontWeight: FontWeight.w600)),
            ),
            if (devices.isEmpty)
              const Padding(
                padding: EdgeInsets.fromLTRB(24, 12, 24, 24),
                child: Row(children: [
                  SizedBox(width: 18, height: 18, child: CircularProgressIndicator(strokeWidth: 2)),
                  SizedBox(width: 14),
                  Expanded(child: Text('Looking for Chromecasts and Google TVs on this Wi-Fi…', style: TextStyle(color: Colors.white70))),
                ]),
              ),
            for (final d in devices)
              ListTile(
                leading: Icon(
                  current?.deviceID == d.deviceID && Cast.connected ? Icons.cast_connected_rounded : Icons.tv_rounded,
                  color: current?.deviceID == d.deviceID && Cast.connected ? Pal.ember : Colors.white70,
                ),
                title: Text(d.friendlyName),
                subtitle: d.modelName == null ? null : Text(d.modelName!, style: const TextStyle(color: Colors.white54)),
                onTap: () async {
                  Navigator.of(sheet).pop();
                  if (current?.deviceID == d.deviceID && Cast.connected) return;
                  if (Cast.connected) await GoogleCastSessionManager.instance.endSession();
                  await GoogleCastSessionManager.instance.startSessionWithDevice(d);
                  if (context.mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(SnackBar(
                      content: Text('Connected to ${d.friendlyName}. Press Play on a film or episode.'),
                    ));
                  }
                },
              ),
            if (Cast.connected)
              ListTile(
                leading: const Icon(Icons.stop_circle_outlined, color: Colors.white70),
                title: const Text('Stop casting'),
                onTap: () {
                  Navigator.of(sheet).pop();
                  GoogleCastSessionManager.instance.endSessionAndStopCasting();
                },
              ),
            const SizedBox(height: 8),
          ]);
        },
      ),
    ),
  );
}

/// What the phone shows while a film plays on the TV: the poster, where it
/// is, and the controls. Used in place of the app's own player when a Cast
/// device is connected (see PlayerPage.createState).
class CastPlayerState extends State<PlayerPage> {
  late Session _session;
  bool _ready = false;
  String? _error;

  /// The stream started this far into the film; the TV counts from 0.
  double _offset = 0;
  /// Where the person is dragging the bar, while they drag.
  double? _dragging;
  int? _audioIndex;
  List<SubtitleInfo> _subs = const [];
  SubtitleInfo? _sub;
  CastMediaPlayerState _state = CastMediaPlayerState.loading;
  Duration _pos = Duration.zero;
  /// A new conversion is starting: ignore the old one's idle/ended state.
  DateTime _loadedAt = DateTime.now();
  final List<StreamSubscription> _listen = [];
  Timer? _saver;

  Playable get item => widget.item;

  double get _position => _dragging ?? (_offset + _pos.inMilliseconds / 1000);

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_ready || _error != null) return;
    _session = SessionScope.of(context);
    _start();
  }

  Future<void> _start() async {
    try {
      final r = await Future.wait<Object?>([
        _session.audioStreams(item.kind, item.id).catchError((_) => const <AudioInfo>[]),
        _session.subtitles(item.kind, item.id).catchError((_) => const <SubtitleInfo>[]),
        _session.refreshMe().catchError((_) {}),
      ]);
      final audio = r[0] as List<AudioInfo>;
      _subs = (r[1] as List<SubtitleInfo>);
      final commentary = RegExp(r'commentary|kommentar', caseSensitive: false);
      final usable = [for (var i = 0; i < audio.length; i++) if (!commentary.hasMatch(audio[i].title ?? '')) i];
      _audioIndex = usable.isEmpty ? (audio.isEmpty ? null : 0) : usable.first;
      _sub = _pickSub();
      _listen.add(GoogleCastRemoteMediaClient.instance.playerPositionStream.listen((p) {
        if (mounted && _dragging == null) setState(() => _pos = p);
      }));
      _listen.add(GoogleCastRemoteMediaClient.instance.mediaStatusStream.listen(_status));
      _listen.add(GoogleCastSessionManager.instance.currentSessionStream.listen((s) {
        if (!Cast.connected && mounted && DateTime.now().difference(_loadedAt).inSeconds > 3) {
          _save();
          Navigator.of(context).maybePop();
        }
      }));
      final start = widget.startAt ?? (widget.resume && !item.watched ? item.positionSecs : 0.0);
      await _load(start);
      _saver = Timer.periodic(const Duration(seconds: 10), (_) => _save());
      if (mounted) setState(() => _ready = true);
    } catch (e) {
      if (mounted) setState(() => _error = 'Could not start casting: $e');
    }
  }

  SubtitleInfo? _pickSub() {
    final group = item.group;
    final last = group == null ? null : _session.lastPick('sub', group);
    if (last == 'off') return null;
    final want = last ?? _session.user?.subLang;
    if (want == null || want.isEmpty) return null;
    final own = _subs.where((s) => isLanguage(want, language: s.language)).toList()
      ..sort((a, b) => (a.forced ? 1 : 0) - (b.forced ? 1 : 0));
    return own.isEmpty ? null : own.first;
  }

  Future<void> _load(double start) async {
    _offset = start;
    _pos = Duration.zero;
    _loadedAt = DateTime.now();
    final url = '${_session.playUrl(item.kind, item.id, height: 1080, start: start, audio: _audioIndex)}&format=mp4';
    final sub = _sub;
    final image = item.image;
    await GoogleCastRemoteMediaClient.instance.loadMedia(
      GoogleCastMediaInformationAndroid(
        contentId: url,
        contentUrl: Uri.parse(url),
        streamType: CastMediaStreamType.buffered,
        contentType: 'video/mp4',
        metadata: GoogleCastMovieMediaMetadata(
          title: item.title,
          subtitle: item.subtitle,
          studio: 'Palantíri',
          images: image == null ? null : [GoogleCastImage(url: Uri.parse(sized(image, 480)))],
        ),
        tracks: sub == null
            ? null
            : [
                GoogleCastMediaTrack(
                  trackId: 1,
                  type: TrackType.text,
                  subtype: TextTrackType.subtitles,
                  trackContentId: '${sub.url}&shift=${start.toStringAsFixed(2)}',
                  trackContentType: 'text/vtt',
                  name: _langName(sub.language) + (sub.forced ? ' (Forced)' : ''),
                  language: _rfc(sub.language),
                ),
              ],
      ),
      autoPlay: true,
      activeTrackIds: sub == null ? const [] : const [1],
    );
  }

  static Rfc5646Language? _rfc(String? code) {
    if (code == null) return null;
    if (isLanguage('en', language: code)) return Rfc5646Language.english;
    if (isLanguage('sv', language: code)) return Rfc5646Language.swedish;
    return null;
  }

  static String _langName(String? code) {
    for (final l in subtitleLanguages) {
      if (code != null && isLanguage(l.code, language: code)) return l.name;
    }
    return code?.toUpperCase() ?? 'Subtitle';
  }

  void _status(GoggleCastMediaStatus? s) {
    if (s == null || !mounted) return;
    setState(() => _state = s.playerState);
    // Ended on the TV (not a restart we asked for): mark it watched.
    final fresh = DateTime.now().difference(_loadedAt).inSeconds < 5;
    if (!fresh && s.playerState == CastMediaPlayerState.idle && s.idleReason == GoogleCastMediaIdleReason.finished) {
      final len = item.lengthSecs;
      if (len == null || _position > len - 300) {
        _session.setWatchedFor(item.kind, item.id, true).catchError((_) {});
        Navigator.of(context).maybePop();
      }
    }
  }

  Future<void> _save() async {
    final pos = _position;
    if (pos < 5) return;
    try {
      await _session.saveProgressFor(item.kind, item.id, pos, item.lengthSecs);
    } catch (_) {}
  }

  Future<void> _seekTo(double secs) async {
    final len = item.lengthSecs;
    var to = secs < 0 ? 0.0 : secs;
    if (len != null && to > len - 5) to = len - 5;
    setState(() {
      _dragging = null;
      _state = CastMediaPlayerState.loading;
    });
    await _load(to);
  }

  void _pickSubtitles() {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: const Color(0xF0141416),
      showDragHandle: true,
      builder: (sheet) => SafeArea(
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          ListTile(
            leading: Icon(_sub == null ? Icons.check_rounded : null, color: Pal.ember),
            title: const Text('Off'),
            onTap: () {
              Navigator.of(sheet).pop();
              _useSub(null);
            },
          ),
          for (final s in _subs)
            ListTile(
              leading: Icon(_sub?.url == s.url ? Icons.check_rounded : null, color: Pal.ember),
              title: Text('${flagFor(language: s.language)} ${_langName(s.language)}${s.forced ? ' (Forced)' : ''}'.trim()),
              onTap: () {
                Navigator.of(sheet).pop();
                _useSub(s);
              },
            ),
        ]),
      ),
    );
  }

  /// Cast can't add a subtitle to a playing stream, so it restarts here
  /// with the new one.
  void _useSub(SubtitleInfo? s) {
    final g = item.group;
    if (g != null) _session.setLastPick('sub', g, s?.language ?? 'off');
    _sub = s;
    _seekTo(_position);
  }

  @override
  void dispose() {
    _save();
    _saver?.cancel();
    for (final s in _listen) {
      s.cancel();
    }
    super.dispose();
  }

  static String _clock(double secs) {
    final s = secs.round();
    final h = s ~/ 3600, m = s ~/ 60 % 60, x = s % 60;
    String two(int v) => v.toString().padLeft(2, '0');
    return h > 0 ? '$h:${two(m)}:${two(x)}' : '$m:${two(x)}';
  }

  @override
  Widget build(BuildContext context) {
    final len = item.lengthSecs;
    final playing = _state == CastMediaPlayerState.playing;
    final busy = !_ready || _state == CastMediaPlayerState.loading || _state == CastMediaPlayerState.buffering;
    return Scaffold(
      backgroundColor: Colors.black,
      body: Stack(children: [
        if (item.image != null)
          Positioned.fill(
            child: Opacity(opacity: 0.22, child: netImage(item.image!, width: 480, fallback: const SizedBox.expand())),
          ),
        SafeArea(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 24),
            child: Column(children: [
              Row(children: [
                IconButton.filledTonal(
                  tooltip: 'Back (keeps playing on the TV)',
                  onPressed: () => Navigator.of(context).pop(),
                  style: IconButton.styleFrom(backgroundColor: Pal.glassHigh),
                  icon: const Icon(Icons.keyboard_arrow_down_rounded, color: Colors.white),
                ),
                const Spacer(),
                const CastButton(filled: true),
              ]),
              const Spacer(),
              if (item.image != null)
                ClipRRect(
                  borderRadius: BorderRadius.circular(18),
                  child: SizedBox(width: 200, child: netImage(item.image!, width: 400, fallback: const SizedBox(height: 120))),
                ),
              const SizedBox(height: 24),
              Text(item.title, textAlign: TextAlign.center, style: const TextStyle(fontSize: 24, fontWeight: FontWeight.w600)),
              if (item.subtitle != null)
                Padding(
                  padding: const EdgeInsets.only(top: 4),
                  child: Text(item.subtitle!, textAlign: TextAlign.center, style: const TextStyle(color: Colors.white70)),
                ),
              const SizedBox(height: 12),
              Row(mainAxisAlignment: MainAxisAlignment.center, children: [
                const Icon(Icons.cast_connected_rounded, size: 18, color: Pal.ember),
                const SizedBox(width: 8),
                Flexible(child: Text('Playing on ${Cast.deviceName}', style: const TextStyle(color: Pal.ember))),
              ]),
              if (_error != null)
                Padding(
                  padding: const EdgeInsets.only(top: 16),
                  child: Text(_error!, textAlign: TextAlign.center, style: const TextStyle(color: Colors.redAccent)),
                ),
              const Spacer(),
              if (len != null && len > 0) ...[
                Slider(
                  value: _position.clamp(0, len).toDouble(),
                  max: len,
                  activeColor: Pal.ember,
                  onChanged: _ready ? (v) => setState(() => _dragging = v) : null,
                  onChangeEnd: _ready ? _seekTo : null,
                ),
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 24),
                  child: Row(children: [
                    Text(_clock(_position), style: const TextStyle(color: Colors.white70)),
                    const Spacer(),
                    Text('-${_clock((len - _position).clamp(0, len).toDouble())}', style: const TextStyle(color: Colors.white70)),
                  ]),
                ),
              ] else
                Text(_clock(_position), style: const TextStyle(color: Colors.white70)),
              const SizedBox(height: 16),
              Row(mainAxisAlignment: MainAxisAlignment.spaceEvenly, children: [
                IconButton(
                  tooltip: 'Subtitles',
                  onPressed: _ready ? _pickSubtitles : null,
                  icon: Icon(Icons.subtitles_rounded, color: _sub == null ? Colors.white54 : Colors.white),
                ),
                IconButton(
                  tooltip: 'Back 10 seconds',
                  iconSize: 34,
                  onPressed: _ready ? () => _seekTo(_position - 10) : null,
                  icon: const Icon(Icons.replay_10_rounded),
                ),
                SizedBox(
                  width: 72,
                  height: 72,
                  child: busy
                      ? const Padding(padding: EdgeInsets.all(18), child: CircularProgressIndicator(strokeWidth: 3, color: Pal.ember))
                      : IconButton.filled(
                          style: IconButton.styleFrom(backgroundColor: Colors.white, foregroundColor: Colors.black),
                          iconSize: 40,
                          onPressed: () => playing ? GoogleCastRemoteMediaClient.instance.pause() : GoogleCastRemoteMediaClient.instance.play(),
                          icon: Icon(playing ? Icons.pause_rounded : Icons.play_arrow_rounded),
                        ),
                ),
                IconButton(
                  tooltip: 'Forward 30 seconds',
                  iconSize: 34,
                  onPressed: _ready ? () => _seekTo(_position + 30) : null,
                  icon: const Icon(Icons.forward_30_rounded),
                ),
                IconButton(
                  tooltip: 'Stop',
                  onPressed: () async {
                    await _save();
                    await GoogleCastRemoteMediaClient.instance.stop();
                    if (context.mounted) Navigator.of(context).pop();
                  },
                  icon: const Icon(Icons.stop_rounded),
                ),
              ]),
            ]),
          ),
        ),
      ]),
    );
  }
}
