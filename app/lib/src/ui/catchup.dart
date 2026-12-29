import 'dart:async';
import 'dart:io' show Platform;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_video/media_kit_video.dart';

import '../device.dart';
import '../reconnect.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import '../sub_look.dart';
import '../video_config.dart';
import 'player_controls.dart';
import 'theme.dart';
import 'tv.dart' show screensaverHold;
import '../words.dart';

int _now() => DateTime.now().millisecondsSinceEpoch ~/ 1000;

String _hm(int unix) {
  final d = DateTime.fromMillisecondsSinceEpoch(unix * 1000);
  return '${d.hour.toString().padLeft(2, '0')}:${d.minute.toString().padLeft(2, '0')}';
}

String _day(int unix) {
  final d = DateTime.fromMillisecondsSinceEpoch(unix * 1000);
  final today = DateTime.now();
  final a = DateTime(d.year, d.month, d.day), b = DateTime(today.year, today.month, today.day);
  final diff = b.difference(a).inDays;
  if (diff == 0) return tr('Today');
  if (diff == 1) return tr('Yesterday');
  final days = [tr('Monday'), tr('Tuesday'), tr('Wednesday'), tr('Thursday'), tr('Friday'), tr('Saturday'), tr('Sunday')];
  return '${days[d.weekday - 1]} ${d.day}/${d.month}';
}

/// Can this programme on this channel be watched again?
bool canCatchUp(ChannelInfo c, ProgrammeInfo p) {
  final t = _now();
  return c.archiveDays > 0 && p.start < t && p.start >= t - c.archiveDays * 86400;
}

/// Plays a programme from the channel's catch-up.
Future<void> playCatchUp(BuildContext context, ChannelInfo c, ProgrammeInfo p) => Navigator.of(context).push(
      PageRouteBuilder(
        transitionDuration: const Duration(milliseconds: 250),
        pageBuilder: (_, _, _) => CatchUpPlayerPage(channel: c, programme: p),
        transitionsBuilder: (_, a, _, child) => FadeTransition(opacity: a, child: child),
      ),
    );

/// The list of what was on, newest first, to watch again.
Future<void> showCatchUp(BuildContext context, ChannelInfo c) async {
  final session = SessionScope.read(context);
  final pick = await showDialog<ProgrammeInfo>(
    context: context,
    builder: (ctx) => Dialog(
      backgroundColor: const Color(0xFF141418),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 560, maxHeight: 620),
        child: FutureBuilder<List<ProgrammeInfo>>(
          future: session.channelProgrammes(c.id),
          builder: (ctx, snap) {
            final t = _now();
            final list = (snap.data ?? const <ProgrammeInfo>[]).where((p) => canCatchUp(c, p)).toList().reversed.toList();
            return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(24, 22, 24, 4),
                child: Text(tr('Watch again · {0}', [c.name]), style: const TextStyle(fontFamily: 'Outfit', fontSize: 20, fontWeight: FontWeight.w600)),
              ),
              Padding(
                padding: const EdgeInsets.fromLTRB(24, 0, 24, 10),
                child: Text(tr('The last {0} {1} of this channel', [c.archiveDays, tr(c.archiveDays == 1 ? 'day' : 'days')]),
                    style: const TextStyle(color: Pal.quiet)),
              ),
              if (snap.connectionState != ConnectionState.done)
                const Padding(padding: EdgeInsets.all(40), child: Center(child: CircularProgressIndicator(color: Colors.white)))
              else if (list.isEmpty)
                Padding(
                  padding: EdgeInsets.fromLTRB(24, 10, 24, 30),
                  child: Text(tr('The guide has nothing from earlier for this channel.'), style: TextStyle(color: Pal.quiet)),
                )
              else
                Flexible(
                  child: ListView.builder(
                    shrinkWrap: true,
                    padding: const EdgeInsets.fromLTRB(10, 0, 10, 16),
                    itemCount: list.length,
                    itemBuilder: (ctx, i) {
                      final p = list[i];
                      final live = p.stop > t;
                      final head = i == 0 || _day(list[i - 1].start) != _day(p.start);
                      return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                        if (head)
                          Padding(
                            padding: const EdgeInsets.fromLTRB(14, 14, 14, 6),
                            child: Text(_day(p.start).toUpperCase(),
                                style: const TextStyle(color: Pal.quiet, fontSize: 12, fontWeight: FontWeight.w700, letterSpacing: 1.2)),
                          ),
                        ListTile(
                          autofocus: i == 0,
                          focusColor: const Color(0x33FFFFFF),
                          shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
                          leading: SizedBox(
                            width: 52,
                            child: Text(_hm(p.start), style: const TextStyle(fontWeight: FontWeight.w600, fontFeatures: [FontFeature.tabularFigures()])),
                          ),
                          title: Text(p.title, maxLines: 1, overflow: TextOverflow.ellipsis),
                          subtitle: Text(live ? tr('On now · start over') : '${_hm(p.start)} – ${_hm(p.stop)}',
                              style: const TextStyle(color: Pal.quiet, fontSize: 12.5)),
                          trailing: Icon(live ? Icons.replay_rounded : Icons.play_arrow_rounded, color: Colors.white),
                          onTap: () => Navigator.pop(ctx, p),
                        ),
                      ]);
                    },
                  ),
                ),
            ]);
          },
        ),
      ),
    ),
  );
  if (pick != null && context.mounted) await playCatchUp(context, c, pick);
}

/// A programme from the past, played from the provider's catch-up. The
/// stream can't seek, so a jump opens it again from the new point
/// (to the minute); jumps in quick succession are added up first.
class CatchUpPlayerPage extends StatefulWidget {
  final ChannelInfo channel;
  final ProgrammeInfo programme;
  const CatchUpPlayerPage({required this.channel, required this.programme, super.key});

  @override
  State<CatchUpPlayerPage> createState() => _CatchUpPlayerPageState();
}

class _CatchUpPlayerPageState extends State<CatchUpPlayerPage> {
  late final Player _player = Player();
  late final VideoController _video = VideoController(_player, configuration: videoConfig());
  late Session _session;
  bool _started = false;

  /// Seconds after the programme's start where the open stream begins.
  int _base = 0;
  double? _target;
  Timer? _commit;
  final List<StreamSubscription> _subs = [];

  /// The first stream has shown a picture: what stops now is a lost
  /// connection, not a missing recording.
  bool _played = false;
  /// The last place that was seen, to go on from.
  double _seen = 0;
  late final _link = Reconnect(open: () => _open(_target ?? _seen, again: true), gone: tr('No connection to the server.'));
  late final _stall = StallWatch(_player, onStall: _lost, patience: (played) => Duration(seconds: played ? 12 : 25));

  int get _length => widget.programme.stop - widget.programme.start;
  double get _position => _target ?? _base + _player.state.position.inMilliseconds / 1000;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_started) return;
    _started = true;
    _session = SessionScope.of(context);
    if (Platform.isAndroid || Platform.isIOS) SystemChrome.setEnabledSystemUIMode(SystemUiMode.immersiveSticky);
    _subs.add(_player.stream.playing.listen((p) => screensaverHold.value = p));
    // mpv reports small stream errors too; only those where nothing plays.
    _subs.add(_player.stream.error.listen((e) {
      final opened = _opened;
      Timer(const Duration(seconds: 6), () {
        if (mounted && opened == _opened && !_moved) _lost();
      });
    }));
    // The stream ended: at the programme's end, or long before it.
    _subs.add(_player.stream.completed.listen((done) {
      if (done && _target == null && (!_moved || _seen < _length - 60)) _lost();
    }));
    _subs.add(_player.stream.position.listen((p) {
      if (p <= Duration.zero) return;
      _moved = true;
      _played = true;
      if (_target == null) _seen = _base + p.inMilliseconds / 1000;
      _link.fine();
    }));
    _stall;
    _open(0);
  }

  /// Counts the streams opened, and whether this one has shown anything.
  int _opened = 0;
  bool _moved = false;

  void _lost() {
    if (!mounted) return;
    // Twice nothing at all: the provider kept no recording.
    if (!_played && _link.tries >= 2) return _link.stop(tr('The provider has no recording of this.'));
    _link.lost();
  }

  Future<void> _open(double secs, {bool again = false}) async {
    if (!mounted) return;
    final at = secs.clamp(0, _length > 60 ? _length - 30 : 0).round();
    final start = widget.programme.start + at;
    _opened++;
    _moved = false;
    _base = at - (start % 60); // the server starts on the whole minute
    _seen = at.toDouble();
    _target = null;
    _stall.reset();
    if (!again) _link.fine();
    setState(() {});
    await _player.open(Media(_session.archiveUrl(widget.channel.id, start, widget.programme.stop)));
  }

  Future<void> _seekTo(double secs) async {
    _commit?.cancel();
    await _open(secs);
  }

  void _jump(double by) {
    final t = ((_target ?? _position) + by).clamp(0, (_length - 30).toDouble()).toDouble();
    setState(() => _target = t);
    _commit?.cancel();
    _commit = Timer(const Duration(milliseconds: 800), () => _seekTo(t));
  }

  @override
  void dispose() {
    _commit?.cancel();
    _stall.dispose();
    _link.dispose();
    for (final s in _subs) {
      s.cancel();
    }
    screensaverHold.value = false;
    if (Platform.isAndroid || Platform.isIOS) SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
    _player.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final p = widget.programme;
    final desktop = !const bool.fromEnvironment('PALANTIRI_FORCE_PHONE') && (Platform.isWindows || Platform.isLinux || Platform.isMacOS);
    return Scaffold(
      backgroundColor: Colors.black,
      body: Stack(children: [
        Positioned.fill(child: LookedVideo(controller: _video)),
        Positioned.fill(
          child: PlayerControls(
            player: _player,
            desktop: desktop && !Device.isTv,
            tv: Device.isTv,
            title: p.title,
            subtitle: '${widget.channel.name} · ${_day(p.start)} ${_hm(p.start)} – ${_hm(p.stop)}',
            position: () => _position,
            duration: () => _length.toDouble(),
            seekTo: _seekTo,
            jump: _jump,
            buttons: const [],
            trick: null,
            onBack: () => Navigator.of(context).maybePop(),
            safe: desktop ? EdgeInsets.zero : MediaQuery.paddingOf(context) + const EdgeInsets.fromLTRB(8, 0, 8, 6),
          ),
        ),
        Positioned.fill(child: ReconnectNote(_link)),
      ]),
    );
  }
}
