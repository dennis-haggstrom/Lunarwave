import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../plain.dart';
import '../mine.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import 'theme.dart';
import 'widgets.dart';
import '../words.dart';

/// The phone as a remote for a TV or computer that is playing (for the
/// same person; an Admin sees everyone's).
class RemotePage extends StatefulWidget {
  const RemotePage({super.key});
  @override
  State<RemotePage> createState() => _RemotePageState();
}

class _RemotePageState extends State<RemotePage> {
  List<Map<String, dynamic>>? _players;
  String? _device;
  Timer? _poll;
  double? _drag;
  String? _error;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_poll == null) {
      _load();
      _poll = Timer.periodic(const Duration(seconds: 2), (_) => _load());
    }
  }

  @override
  void dispose() {
    _poll?.cancel();
    super.dispose();
  }

  Future<void> _load() async {
    final s = SessionScope.of(context);
    try {
      final list = (await callServer(s, 'GET', '/api/remote/players') as List).cast<Map<String, dynamic>>();
      final mine = s.deviceId;
      list.removeWhere((p) => p['device'] == mine);
      if (!mounted) return;
      setState(() {
        _players = list;
        _error = null;
        if (_device == null || !list.any((p) => p['device'] == _device)) _device = list.firstOrNull?['device'] as String?;
      });
    } catch (e) {
      if (mounted) setState(() => _error = plain(e));
    }
  }

  Future<void> _send(String cmd, [Object? value]) async {
    final d = _device;
    if (d == null) return;
    try {
      await callServer(SessionScope.of(context), 'POST', '/api/remote/players/$d/command', body: {'cmd': cmd, 'value': value});
      Future.delayed(const Duration(milliseconds: 900), _load);
    } catch (e) {
      final gone = e is ServerError && e.status == 404;
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(gone ? tr('It stopped playing.') : plain(e))));
      _load();
    }
  }

  static String _clock(num secs) {
    final s = secs.round();
    final h = s ~/ 3600, m = (s % 3600) ~/ 60, x = s % 60;
    String two(int v) => v.toString().padLeft(2, '0');
    return h > 0 ? '$h:${two(m)}:${two(x)}' : '$m:${two(x)}';
  }

  Future<void> _pick(String title, List tracks, String cmd) async {
    final v = await showModalBottomSheet<String>(
      context: context,
      builder: (context) => SafeArea(
        child: ListView(shrinkWrap: true, children: [
          Padding(padding: const EdgeInsets.fromLTRB(24, 20, 24, 8), child: Text(title, style: const TextStyle(color: Pal.quiet, letterSpacing: 2))),
          for (final t in tracks)
            ListTile(
              title: Text('${t['name']}'),
              trailing: t['on'] == true ? const Icon(Icons.check_rounded) : null,
              onTap: () => Navigator.pop(context, t['id'] as String),
            ),
        ]),
      ),
    );
    if (v != null) _send(cmd, v);
  }

  @override
  Widget build(BuildContext context) {
    final s = SessionScope.of(context);
    final players = _players;
    final p = players?.where((x) => x['device'] == _device).firstOrNull;
    return Scaffold(
      backgroundColor: Pal.black,
      appBar: AppBar(title: Text(tr('Remote')), backgroundColor: Pal.black),
      body: SafeArea(
        child: players == null
            ? Center(child: _error != null ? Text(_error!) : const CircularProgressIndicator())
            : players.isEmpty
                ? Center(
                    child: Padding(
                      padding: EdgeInsets.all(32),
                      child: Text(tr('Nothing is playing on your TV or computer right now. Start something there and it shows up here.'),
                          textAlign: TextAlign.center, style: TextStyle(color: Pal.quiet, fontSize: 16)),
                    ),
                  )
                : ListView(padding: EdgeInsets.symmetric(vertical: 20, horizontal: math.max(20, (MediaQuery.sizeOf(context).width - 560) / 2)), children: [
                    if (players.length > 1)
                      Wrap(spacing: 8, children: [
                        for (final x in players)
                          ChoiceChip(
                            label: Text('${x['name']} · ${x['who']}'),
                            selected: x['device'] == _device,
                            onSelected: (_) => setState(() => _device = x['device'] as String),
                          ),
                      ]),
                    if (p != null) ...[
                      const SizedBox(height: 20),
                      Row(children: [
                        if (p['poster_url'] != null)
                          ClipRRect(
                            borderRadius: BorderRadius.circular(10),
                            child: SizedBox(
                              width: 80,
                              height: 120,
                              child: netImage('${serverBase(baseUrl: s.serverUrl)}${p['poster_url']}', width: 160, fallback: const ColoredBox(color: Pal.glass)),
                            ),
                          ),
                        const SizedBox(width: 16),
                        Expanded(
                          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                            Text('${p['name']}', style: const TextStyle(color: Pal.quiet)),
                            Text('${p['title']}', style: const TextStyle(fontFamily: 'Outfit', fontSize: 22, fontWeight: FontWeight.w600)),
                            if (p['subtitle'] != null) Text('${p['subtitle']}', style: const TextStyle(color: Pal.quiet)),
                          ]),
                        ),
                      ]),
                      const SizedBox(height: 28),
                      if (p['duration'] is num && (p['duration'] as num) > 0) ...[
                        Slider(
                          value: (_drag ?? (p['pos'] as num).toDouble()).clamp(0, (p['duration'] as num).toDouble()),
                          max: (p['duration'] as num).toDouble(),
                          onChanged: (v) => setState(() => _drag = v),
                          onChangeEnd: (v) {
                            _send('seek', v);
                            setState(() => _drag = null);
                          },
                        ),
                        Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 22),
                          child: Row(children: [
                            Text(_clock(_drag ?? p['pos'] as num), style: const TextStyle(color: Pal.quiet)),
                            const Spacer(),
                            Text(_clock(p['duration'] as num), style: const TextStyle(color: Pal.quiet)),
                          ]),
                        ),
                      ],
                      const SizedBox(height: 24),
                      Row(mainAxisAlignment: MainAxisAlignment.spaceEvenly, children: [
                        IconButton(tooltip: tr('Back 10 seconds'), iconSize: 40, onPressed: () => _send('jump', -10), icon: const Icon(Icons.replay_10_rounded)),
                        IconButton.filled(
                          tooltip: p['playing'] == true ? tr('Pause') : tr('Play'),
                          iconSize: 56,
                          onPressed: () => _send(p['playing'] == true ? 'pause' : 'play'),
                          icon: Icon(p['playing'] == true ? Icons.pause_rounded : Icons.play_arrow_rounded),
                        ),
                        IconButton(tooltip: tr('Forward 30 seconds'), iconSize: 40, onPressed: () => _send('jump', 30), icon: const Icon(Icons.forward_30_rounded)),
                      ]),
                      const SizedBox(height: 28),
                      Wrap(spacing: 12, runSpacing: 12, alignment: WrapAlignment.center, children: [
                        OutlinedButton.icon(
                          onPressed: () => _pick(tr('SUBTITLES'), p['subs'] as List, 'sub'),
                          icon: const Icon(Icons.subtitles_outlined),
                          label: Text((p['subs'] as List).where((t) => t['on'] == true).map((t) => t['name']).firstOrNull?.toString() ?? tr('Subtitles')),
                        ),
                        OutlinedButton.icon(
                          onPressed: () => _pick(tr('AUDIO'), p['audio'] as List, 'audio'),
                          icon: const Icon(Icons.audiotrack_rounded),
                          label: Text(tr('Audio')),
                        ),
                        OutlinedButton.icon(
                          onPressed: () => _send('stop'),
                          icon: const Icon(Icons.stop_rounded),
                          label: Text(tr('Stop')),
                        ),
                      ]),
                    ],
                  ]),
      ),
    );
  }
}
