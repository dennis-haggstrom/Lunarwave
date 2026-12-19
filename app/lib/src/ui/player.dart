import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_video/media_kit_video.dart';

import '../rust/api/palantiri.dart';
import '../session.dart';

/// Full-screen playback with mpv (through media_kit). Saves where you are
/// every 10 seconds and when you leave.
class PlayerPage extends StatefulWidget {
  final Film film;
  final bool resume;
  const PlayerPage({required this.film, required this.resume, super.key});

  @override
  State<PlayerPage> createState() => _PlayerPageState();
}

class _PlayerPageState extends State<PlayerPage> {
  late final Player _player = Player();
  late final VideoController _video = VideoController(_player);
  late final Session _session;
  Timer? _saver;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_saver != null) return;
    _session = SessionScope.of(context);
    final start = widget.resume && !widget.film.watched ? widget.film.positionSecs : 0.0;
    _player.open(Media(_session.streamUrl(widget.film.id), start: Duration(milliseconds: (start * 1000).round())));
    _saver = Timer.periodic(const Duration(seconds: 10), (_) => _save());
  }

  Future<void> _save() async {
    final pos = _player.state.position.inMilliseconds / 1000;
    final dur = _player.state.duration.inMilliseconds / 1000;
    if (pos < 5) return;
    try {
      await _session.saveProgress(widget.film.id, pos, dur > 0 ? dur : null);
    } catch (_) {}
  }

  @override
  void dispose() {
    _saver?.cancel();
    _save().whenComplete(_player.dispose);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
        backgroundColor: Colors.black,
        body: MaterialDesktopVideoControlsTheme(
          normal: const MaterialDesktopVideoControlsThemeData(
            seekBarThumbColor: Colors.white,
            seekBarPositionColor: Colors.white,
            topButtonBar: [BackButton(color: Colors.white)],
          ),
          fullscreen: const MaterialDesktopVideoControlsThemeData(),
          child: MaterialVideoControlsTheme(
            normal: const MaterialVideoControlsThemeData(
              seekBarThumbColor: Colors.white,
              seekBarPositionColor: Colors.white,
              topButtonBar: [BackButton(color: Colors.white)],
            ),
            fullscreen: const MaterialVideoControlsThemeData(),
            child: Video(controller: _video, controls: AdaptiveVideoControls),
          ),
        ),
      );
}
