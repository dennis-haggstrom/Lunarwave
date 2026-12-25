import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_video/media_kit_video.dart';
import 'package:path_provider/path_provider.dart';

import '../rust/api/palantiri.dart';
import '../session.dart';
import '../video_config.dart';

/// The big Home picture starts to move: after a moment, a short silent
/// clip from the film fades in over its still picture. The server makes
/// each clip once, so the first time there may be none yet.
class HeroClip extends StatefulWidget {
  final int filmId;

  /// True while the clip plays (the picture then waits to change), false
  /// when it is over.
  final ValueChanged<bool> onPlaying;
  const HeroClip({required this.filmId, required this.onPlaying, super.key});

  @override
  State<HeroClip> createState() => _HeroClipState();
}

class _HeroClipState extends State<HeroClip> with WidgetsBindingObserver {
  Timer? _wait;
  Player? _player;
  VideoController? _video;
  StreamSubscription<bool>? _done;
  bool _shown = false;
  bool _current = true;

  /// Counts up whenever a start is called off, so a slow one gives up.
  int _run = 0;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    // Another page on top (a film, the player): stop, and start over after.
    _current = ModalRoute.isCurrentOf(context) ?? true;
    _current ? _plan() : _stop();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      if (_current) _plan();
    } else if (state != AppLifecycleState.inactive) {
      _stop();
    }
  }

  void _plan() {
    if (_wait != null || _player != null) return;
    _wait = Timer(const Duration(milliseconds: 2500), _start);
  }

  Future<void> _start() async {
    final run = ++_run;
    final s = SessionScope.read(context);
    final file = await _clip(s, widget.filmId);
    if (file == null || !mounted || run != _run) return;
    final player = Player();
    final video = VideoController(player, configuration: videoConfig());
    _player = player;
    _video = video;
    setState(() {});
    try {
      await player.setVolume(0);
      if (run != _run) return;
      await player.open(Media(file.path));
      await video.waitUntilFirstFrameRendered.timeout(const Duration(seconds: 6));
    } catch (_) {
      if (run == _run) _stop();
      return;
    }
    if (!mounted || run != _run) return;
    _done = player.stream.completed.listen((d) {
      if (d) _finish();
    });
    setState(() => _shown = true);
    widget.onPlaying(true);
  }

  Future<void> _finish() async {
    if (!_shown || !mounted) return;
    setState(() => _shown = false);
    final run = _run;
    await Future<void>.delayed(const Duration(milliseconds: 700));
    if (!mounted || run != _run) return;
    _drop();
    setState(() {});
    widget.onPlaying(false);
  }

  void _stop() {
    _run++;
    final told = _shown;
    _shown = false;
    _drop();
    if (told) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) widget.onPlaying(false);
      });
    }
  }

  void _drop() {
    _wait?.cancel();
    _wait = null;
    _done?.cancel();
    _done = null;
    final p = _player;
    _player = null;
    _video = null;
    if (p != null) unawaited(p.dispose());
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _run++;
    _drop();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => _video == null
      ? const SizedBox.shrink()
      : IgnorePointer(
          child: AnimatedOpacity(
            opacity: _shown ? 1 : 0,
            duration: const Duration(milliseconds: 700),
            child: Video(controller: _video!, controls: NoVideoControls, fit: BoxFit.cover, fill: Colors.transparent),
          ),
        );

  /// The clip on this device, fetched once; null while the server makes it.
  static Future<File?> _clip(Session s, int id) async {
    final c = HttpClient()..connectionTimeout = const Duration(seconds: 6);
    try {
      final dir = Directory('${(await getTemporaryDirectory()).path}/palantiri-clips');
      await dir.create(recursive: true);
      final file = File('${dir.path}/${id}b.mp4');
      if (await file.exists()) return file;
      final req = await c.getUrl(Uri.parse('${serverBase(baseUrl: s.serverUrl)}/api/movies/$id/preview'));
      req.headers.set(HttpHeaders.authorizationHeader, 'Bearer ${s.token}');
      final res = await req.close().timeout(const Duration(seconds: 10));
      if (res.statusCode != 200) {
        await res.drain<void>();
        return null;
      }
      final part = File('${file.path}.${DateTime.now().microsecondsSinceEpoch}');
      await res.pipe(part.openWrite());
      await part.rename(file.path);
      await _prune(dir);
      return file;
    } catch (_) {
      return null;
    } finally {
      c.close();
    }
  }

  /// Keeps the newest 15 clips (about 250 MB).
  static Future<void> _prune(Directory dir) async {
    final files = await dir.list().where((e) => e is File).cast<File>().toList();
    if (files.length <= 15) return;
    final dated = [for (final f in files) (f, (await f.stat()).modified)]..sort((a, b) => b.$2.compareTo(a.$2));
    for (final (f, _) in dated.skip(15)) {
      try {
        await f.delete();
      } catch (_) {}
    }
  }
}
