import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_video/media_kit_video.dart';

import '../device.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import 'theme.dart';

/// Something that plays: a film or an episode.
class Playable {
  final MediaKind kind;
  final int id;
  final String title;
  final String? subtitle;
  final double positionSecs;
  final bool watched;
  const Playable({required this.kind, required this.id, required this.title, this.subtitle, this.positionSecs = 0, this.watched = false});

  factory Playable.film(Film f) =>
      Playable(kind: MediaKind.movie, id: f.id, title: f.title, subtitle: f.year?.toString(), positionSecs: f.positionSecs, watched: f.watched);

  factory Playable.episode(EpisodeInfo e) => Playable(
        kind: MediaKind.episode,
        id: e.id,
        title: e.showTitle,
        subtitle: 'S${e.season} · E${e.episode}${e.title == null ? '' : '  ${e.title}'}',
        positionSecs: e.positionSecs,
        watched: e.watched,
      );
}

/// Full-screen playback with mpv. Plays the file as it is when this device
/// decodes AV1, otherwise asks the server to convert. Picks the surround or
/// stereo audio track to suit the device, saves progress every 10 seconds,
/// and rolls on to the next episode.
class PlayerPage extends StatefulWidget {
  final Playable item;
  final bool resume;
  const PlayerPage({required this.item, required this.resume, super.key});

  @override
  State<PlayerPage> createState() => _PlayerPageState();
}

class _PlayerPageState extends State<PlayerPage> {
  late final Player _player = Player();
  late final VideoController _video = VideoController(_player);
  late Session _session;
  Device? _device;
  Timer? _saver;
  final List<StreamSubscription> _subs = [];

  /// Height we ask the server to convert to; null = the original file.
  int? _height;
  /// When converting, the stream starts at this point of the film.
  double _offset = 0;
  int? _audioIndex;
  List<AudioInfo> _audio = const [];
  List<SubtitleInfo> _sideSubs = const [];
  bool _audioPicked = false;
  bool _badge = true;
  EpisodeInfo? _next;
  int? _countdown;
  Timer? _countdownTimer;
  bool _started = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_started) return;
    _started = true;
    _session = SessionScope.of(context);
    _start();
  }

  Future<void> _start() async {
    final item = widget.item;
    _device = await Device.get();
    final q = _session.quality;
    _height = switch (q) {
      'original' => null,
      'auto' => _device!.av1 ? null : 1080,
      _ => int.tryParse(q),
    };
    try {
      _audio = await _session.audioStreams(item.kind, item.id);
    } catch (_) {}
    try {
      _sideSubs = await _session.subtitles(item.kind, item.id);
    } catch (_) {}
    if (item.kind == MediaKind.episode) {
      try {
        _next = (await _session.episode(item.id)).next;
      } catch (_) {}
    }
    _audioIndex = _pickAudio(_audio.map((a) => a.channels ?? 2).toList());
    final start = widget.resume && !item.watched ? item.positionSecs : 0.0;
    await _open(start);

    _subs.add(_player.stream.tracks.listen((t) {
      // Original file: mpv sees all tracks, choose ours once.
      if (_height == null && !_audioPicked && t.audio.length > 2) {
        final real = t.audio.where((a) => a.id != 'auto' && a.id != 'no').toList();
        final i = _pickAudio(real.map((a) => a.channelscount ?? 2).toList());
        if (i != null && i < real.length) _player.setAudioTrack(real[i]);
        _audioPicked = true;
      }
    }));
    _subs.add(_player.stream.completed.listen((done) {
      if (done) _ended();
    }));
    _saver = Timer.periodic(const Duration(seconds: 10), (_) => _save());
    Future.delayed(const Duration(seconds: 5), () {
      if (mounted) setState(() => _badge = false);
    });
    if (mounted) setState(() {});
  }

  /// Surround on a surround TV, the stereo track everywhere else, unless
  /// the user chose otherwise for this device.
  int? _pickAudio(List<int> channels) {
    if (channels.isEmpty) return null;
    final want = switch (_session.audioChoice) {
      'surround' => true,
      'stereo' => false,
      _ => (_device?.channels ?? 2) > 2,
    };
    var best = 0;
    for (var i = 0; i < channels.length; i++) {
      if (want ? channels[i] > channels[best] : (channels[i] == 2 && channels[best] != 2)) best = i;
    }
    return best;
  }

  Future<void> _open(double start) async {
    final item = widget.item;
    if (_height == null) {
      _offset = 0;
      await _player.open(Media(_session.playUrl(item.kind, item.id), start: Duration(milliseconds: (start * 1000).round())));
    } else {
      _offset = start;
      await _player.open(Media(_session.playUrl(item.kind, item.id, height: _height, start: start, audio: _audioIndex)));
    }
  }

  double get _position => _offset + _player.state.position.inMilliseconds / 1000;
  double? get _duration {
    final d = _player.state.duration.inMilliseconds / 1000;
    return d > 0 ? d + _offset : null;
  }

  Future<void> _save() async {
    final pos = _position;
    if (pos < 5) return;
    try {
      await _session.saveProgressFor(widget.item.kind, widget.item.id, pos, _duration);
    } catch (_) {}
  }

  /// Seeking a converted stream restarts the conversion at the new point.
  Future<void> _jump(double by) async {
    if (_height == null) {
      await _player.seek(_player.state.position + Duration(milliseconds: (by * 1000).round()));
    } else {
      await _open((_position + by).clamp(0, double.infinity));
    }
  }

  void _ended() {
    _save();
    final next = _next;
    if (next == null || !_session.autoplayNext) return;
    setState(() => _countdown = 10);
    _countdownTimer = Timer.periodic(const Duration(seconds: 1), (t) {
      if (!mounted) return t.cancel();
      if ((_countdown ?? 0) <= 1) {
        t.cancel();
        _playNext();
      } else {
        setState(() => _countdown = _countdown! - 1);
      }
    });
  }

  void _playNext() {
    final next = _next;
    if (next == null) return;
    _countdownTimer?.cancel();
    Navigator.of(context).pushReplacement(PageRouteBuilder(
      pageBuilder: (_, _, _) => PlayerPage(item: Playable.episode(next), resume: true),
      transitionsBuilder: (_, a, _, c) => FadeTransition(opacity: a, child: c),
    ));
  }

  @override
  void dispose() {
    _saver?.cancel();
    _countdownTimer?.cancel();
    for (final s in _subs) {
      s.cancel();
    }
    _save().whenComplete(_player.dispose);
    super.dispose();
  }

  Future<void> _tracks() async {
    final t = _player.state.tracks;
    final current = _player.state.track;
    await showModalBottomSheet<void>(
      context: context,
      backgroundColor: const Color(0xF2141418),
      shape: const RoundedRectangleBorder(borderRadius: BorderRadius.vertical(top: Radius.circular(28))),
      builder: (context) {
        Widget head(String s) => Padding(
              padding: const EdgeInsets.fromLTRB(24, 20, 24, 8),
              child: Text(s, style: const TextStyle(color: Pal.quiet, fontSize: 12.5, letterSpacing: 2, fontWeight: FontWeight.w600)),
            );
        Widget row(String label, bool selected, VoidCallback onTap) => ListTile(
              contentPadding: const EdgeInsets.symmetric(horizontal: 24),
              title: Text(label),
              trailing: selected ? const Icon(Icons.check_rounded, color: Colors.white) : null,
              onTap: () {
                onTap();
                Navigator.of(context).pop();
              },
            );
        String chan(int? c) => switch (c) { 8 => '7.1', 6 => '5.1', 2 => 'Stereo', 1 => 'Mono', null => '', _ => '$c ch' };
        final audio = _height == null
            ? [
                for (final a in t.audio.where((a) => a.id != 'auto' && a.id != 'no'))
                  row(
                    [a.title ?? a.language ?? 'Track ${a.id}', chan(a.channelscount), a.codec ?? ''].where((s) => s.isNotEmpty).join(' · '),
                    current.audio.id == a.id,
                    () => _player.setAudioTrack(a),
                  ),
              ]
            : [
                for (final a in _audio)
                  row(
                    [a.title ?? a.language ?? 'Track ${a.index + 1}', chan(a.channels?.toInt()), a.codec ?? ''].where((s) => s.isNotEmpty).join(' · '),
                    _audioIndex == a.index,
                    () {
                      _audioIndex = a.index;
                      _open(_position);
                    },
                  ),
              ];
        final embedded = _height == null ? t.subtitle.where((s) => s.id != 'auto' && s.id != 'no').toList() : <SubtitleTrack>[];
        return SafeArea(
          child: ListView(shrinkWrap: true, children: [
            head('AUDIO'),
            ...audio,
            head('SUBTITLES'),
            row('Off', current.subtitle.id == 'no', () => _player.setSubtitleTrack(SubtitleTrack.no())),
            for (final s in embedded) row(s.title ?? s.language ?? 'Subtitle ${s.id}', current.subtitle.id == s.id, () => _player.setSubtitleTrack(s)),
            for (final s in _sideSubs)
              row(
                '${s.language?.toUpperCase() ?? 'Subtitle'}${s.forced ? ' (forced)' : ''} · file',
                current.subtitle.id == s.url,
                () => _player.setSubtitleTrack(SubtitleTrack.uri(s.url, title: s.language, language: s.language)),
              ),
            const SizedBox(height: 12),
          ]),
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final item = widget.item;
    final converted = _height != null;
    final buttons = <Widget>[
      IconButton(tooltip: 'Back 10 seconds', onPressed: () => _jump(-10), icon: const Icon(Icons.replay_10_rounded, color: Colors.white)),
      IconButton(tooltip: 'Forward 30 seconds', onPressed: () => _jump(30), icon: const Icon(Icons.forward_30_rounded, color: Colors.white)),
      IconButton(tooltip: 'Audio and subtitles', onPressed: _tracks, icon: const Icon(Icons.subtitles_rounded, color: Colors.white)),
      if (_next != null)
        IconButton(tooltip: 'Next episode', onPressed: _playNext, icon: const Icon(Icons.skip_next_rounded, color: Colors.white)),
    ];
    final top = <Widget>[
      const BackButton(color: Colors.white),
      const SizedBox(width: 8),
      Expanded(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
          Text(item.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Colors.white, fontWeight: FontWeight.w600, fontSize: 16)),
          if (item.subtitle != null)
            Text(item.subtitle!, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.quiet, fontSize: 13)),
        ]),
      ),
    ];
    return Scaffold(
      backgroundColor: Colors.black,
      body: Stack(children: [
        MaterialDesktopVideoControlsTheme(
          normal: MaterialDesktopVideoControlsThemeData(
            seekBarThumbColor: Colors.white,
            seekBarPositionColor: Colors.white,
            topButtonBar: top,
            bottomButtonBar: [
              const MaterialDesktopPlayOrPauseButton(),
              ...buttons,
              const MaterialDesktopVolumeButton(),
              if (!converted) const MaterialDesktopPositionIndicator(),
              const Spacer(),
              const MaterialDesktopFullscreenButton(),
            ],
            displaySeekBar: !converted,
          ),
          fullscreen: const MaterialDesktopVideoControlsThemeData(),
          child: MaterialVideoControlsTheme(
            normal: MaterialVideoControlsThemeData(
              seekBarThumbColor: Colors.white,
              seekBarPositionColor: Colors.white,
              topButtonBar: top,
              bottomButtonBar: [...buttons, const Spacer(), if (!converted) const MaterialPositionIndicator()],
              displaySeekBar: !converted,
            ),
            fullscreen: const MaterialVideoControlsThemeData(),
            child: Video(controller: _video, controls: AdaptiveVideoControls),
          ),
        ),
        // Which way it plays, shown for a few seconds.
        Positioned(
          top: 18,
          right: 18,
          child: IgnorePointer(
            child: AnimatedOpacity(
              opacity: _badge && _device != null ? 1 : 0,
              duration: const Duration(milliseconds: 600),
              child: Container(
                padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
                decoration: BoxDecoration(color: const Color(0xB3000000), borderRadius: BorderRadius.circular(40)),
                child: Text(
                  converted ? 'Converting for this device · ${_height}p' : 'Playing original',
                  style: const TextStyle(color: Colors.white, fontSize: 13, fontWeight: FontWeight.w500),
                ),
              ),
            ),
          ),
        ),
        if (_countdown != null && _next != null)
          Positioned(
            right: 32,
            bottom: 110,
            child: _NextCard(next: _next!, seconds: _countdown!, onPlay: _playNext, onCancel: () {
              _countdownTimer?.cancel();
              setState(() => _countdown = null);
            }),
          ),
      ]),
    );
  }
}

class _NextCard extends StatelessWidget {
  final EpisodeInfo next;
  final int seconds;
  final VoidCallback onPlay;
  final VoidCallback onCancel;
  const _NextCard({required this.next, required this.seconds, required this.onPlay, required this.onCancel});

  @override
  Widget build(BuildContext context) => TweenAnimationBuilder<double>(
        tween: Tween(begin: 0, end: 1),
        duration: const Duration(milliseconds: 500),
        curve: Curves.easeOutCubic,
        builder: (context, v, c) => Opacity(opacity: v, child: Transform.translate(offset: Offset(30 * (1 - v), 0), child: c)),
        child: Container(
          width: 340,
          padding: const EdgeInsets.all(18),
          decoration: BoxDecoration(color: const Color(0xE6141418), borderRadius: BorderRadius.circular(22)),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
            Text('NEXT EPISODE IN $seconds', style: const TextStyle(color: Pal.quiet, fontSize: 12, letterSpacing: 2, fontWeight: FontWeight.w600)),
            const SizedBox(height: 8),
            Text('S${next.season} · E${next.episode}  ${next.title ?? ''}', style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
            const SizedBox(height: 14),
            Row(children: [
              FilledButton(autofocus: true, onPressed: onPlay, child: const Text('Play now')),
              const SizedBox(width: 10),
              OutlinedButton(onPressed: onCancel, child: const Text('Cancel')),
            ]),
          ]),
        ),
      );
}
