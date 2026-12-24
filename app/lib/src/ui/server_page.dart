import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../mine.dart';
import '../server_update.dart';
import '../session.dart';
import 'account.dart' show PeoplePage;
import 'livetv.dart' show showLiveTvSettings;
import 'server_parts.dart';
import 'server_work.dart';
import 'theme.dart';

/// The Keeper's server from the phone: how it is doing, who is watching,
/// a new version, and the way to everything it works on.
class ServerPage extends StatefulWidget {
  const ServerPage({super.key});

  @override
  State<ServerPage> createState() => _ServerPageState();
}

class _ServerPageState extends State<ServerPage> with ServerPolling {
  Map<String, dynamic>? _o;
  Map<String, dynamic>? _version;
  Map<String, dynamic>? _proc;
  Map<String, dynamic>? _scan;
  List<Map<String, dynamic>> _streams = const [];
  DateTime? _versionAt;
  UpdateWatch? _watch;
  bool _checking = false;
  bool _sending = false;

  @override
  Duration get every => Duration(seconds: _watch != null && !_watch!.done ? 2 : 5);

  @override
  Future<void> load(Session s) async {
    final w = _watch;
    if (w != null && !w.done) {
      await _follow(s, w);
      if (!w.done) return;
    }
    final at = _versionAt;
    if (at == null || DateTime.now().difference(at) > const Duration(minutes: 10)) unawaited(_look(s));
    final r = await Future.wait([
      callServer(s, 'GET', '/api/admin/overview'),
      callServer(s, 'GET', '/api/admin/processing'),
      callServer(s, 'GET', '/api/library/status'),
      callServer(s, 'GET', '/api/streams'),
    ]);
    if (!mounted) return;
    setState(() {
      _o = r[0] as Map<String, dynamic>;
      _proc = r[1] as Map<String, dynamic>;
      _scan = r[2] as Map<String, dynamic>;
      _streams = (r[3] as List).cast<Map<String, dynamic>>();
    });
  }

  /// One look at how far the change of version is. The server is away for a
  /// while in the middle, and that is no trouble.
  Future<void> _follow(Session s, UpdateWatch w) async {
    Map<String, dynamic>? v;
    try {
      v = await callServer(s, 'GET', '/api/admin/version', timeout: const Duration(seconds: 8)) as Map<String, dynamic>;
    } catch (e) {
      if (e is ServerError && e.status == 401) w.signedOut();
    }
    if (!mounted) return;
    setState(() {
      w.see(v);
      if (w.done && v != null) _version = v;
    });
  }

  /// Which version runs and which is newest. Apart from the rest, as it may
  /// have to wait for the place new versions come from.
  Future<Map<String, dynamic>?> _look(Session s, {bool fresh = false}) async {
    _versionAt = DateTime.now();
    try {
      final v = await callServer(s, 'GET', '/api/admin/version${fresh ? '?fresh=true' : ''}', timeout: const Duration(seconds: 40)) as Map<String, dynamic>;
      if (!mounted) return v;
      setState(() {
        _version = v;
        if (_watch == null && UpdateWatch.busy(v)) _watch = UpdateWatch(v);
      });
      return v;
    } catch (_) {
      _versionAt = null;
      return null;
    }
  }

  Future<void> _check() async {
    setState(() => _checking = true);
    final v = await _look(SessionScope.read(context), fresh: true);
    if (!mounted) return;
    setState(() => _checking = false);
    final latest = v?['latest'] as int?, image = v?['image'] as int?;
    tell(context, latest == null || image == null
        ? 'Couldn’t check right now.'
        : latest > image
            ? 'Version $latest is ready.'
            : 'You have the newest version.');
  }

  /// What a restart interrupts right now.
  String? get _interrupts {
    final people = [(_o?['watching'] as List?)?.length ?? 0, _streams.length].reduce((a, b) => a > b ? a : b);
    final jobs = (_proc?['live'] as List?)?.length ?? 0;
    final l = [
      if (people > 0) '${count(people, 'person is', 'people are')} watching and will be interrupted.',
      if (jobs > 0) '${count(jobs, 'file is', 'files are')} being converted and will start over from the beginning.',
    ];
    return l.isEmpty ? null : l.join('\n');
  }

  Future<void> _change(String path) async {
    final before = _version!;
    setState(() => _sending = true);
    try {
      await callServer(SessionScope.read(context), 'POST', path, timeout: const Duration(seconds: 40));
      if (!mounted) return;
      setState(() => _watch = UpdateWatch(before));
      unawaited(refresh());
    } catch (e) {
      if (mounted) tell(context, why(e));
    } finally {
      if (mounted) setState(() => _sending = false);
    }
  }

  Future<void> _update() async {
    final v = _version!;
    final ok = await confirm(
      context,
      title: 'Update to version ${v['latest']}?',
      text: 'The new version is downloaded first. Then the server is away for about a minute while it restarts. '
          'If the new version doesn’t work, version ${v['image']} comes back by itself.',
      warning: _interrupts,
      yes: 'Update',
      no: 'Not now',
    );
    if (ok && mounted) await _change('/api/admin/update');
  }

  Future<void> _goBack() async {
    final v = _version!;
    final p = v['previous'] as Map;
    final since = p['since'] as String?;
    final undone = p['old_data'] != true
        ? null
        : 'Version ${p['build']} can’t read the database as it is now, so the copy from ${since == null ? 'before the update' : dayText(since)} is put back. '
            'Everything since then is undone: what people watched, new requests, new people and changed settings. '
            'Films and shows are not touched, and today’s database is kept in the backups folder.';
    final ok = await confirm(
      context,
      title: 'Go back to version ${p['build']}?',
      text: 'The server is away for about a minute while it restarts.${undone == null ? ' Everything people watched and changed is kept.' : ''}',
      warning: [?undone, ?_interrupts].join('\n\n').trim().isEmpty ? null : [?undone, ?_interrupts].join('\n\n'),
      yes: 'Go back',
      no: 'Stay on ${v['image']}',
    );
    if (ok && mounted) await _change('/api/admin/update/back');
  }

  void _open(Widget page) => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => page)).then((_) {
        if (mounted) refresh();
      });

  @override
  Widget build(BuildContext context) {
    final o = _o;
    final following = _watch != null && !_watch!.done;
    return ServerShell(
      title: 'Your server',
      text: 'How it is doing, and what it is working on.',
      trouble: following ? null : trouble,
      loading: o == null && _watch == null,
      onRefresh: refresh,
      children: [
        ?_versionCard(),
        // While it changes version there is nothing else to see or press.
        if (o != null && !following) ...[
          _health(o),
          _playing(o),
          _working(),
          ServerTile(
            icon: Icons.subtitles_rounded,
            title: 'Subtitles',
            text: 'What is missing or wrong, and fixing it.',
            onTap: () => _open(const ServerSubtitlesPage()),
          ),
          ServerTile(
            icon: Icons.cleaning_services_rounded,
            title: 'Clean up',
            text: 'Films nobody has watched for a while, biggest first.',
            onTap: () => _open(const CleanUpPage()),
          ),
          ServerTile(
            icon: Icons.history_rounded,
            title: 'Activity',
            text: 'Everything the server did, problems too.',
            onTap: () => _open(const ActivityPage()),
          ),
          ServerTile(
            icon: Icons.group_rounded,
            title: 'People',
            text: '${count((o['counts'] as Map)['people'] as int, 'person', 'people')} can sign in here.',
            onTap: () => _open(const PeoplePage()),
          ),
          ServerTile(
            icon: Icons.live_tv_rounded,
            title: 'Live TV',
            text: '${(o['counts'] as Map)['channels']} channels. Your provider and its groups.',
            onTap: () => showLiveTvSettings(context),
          ),
          _library(o),
          ?_versionRow(),
          const Padding(
            padding: EdgeInsets.fromLTRB(4, 8, 4, 0),
            child: Quiet('Flows, libraries and the sound and HDR checks are on the server’s web page.'),
          ),
        ],
      ],
    );
  }

  Widget? _versionCard() {
    final w = _watch;
    if (w != null) {
      return Glass(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          CardTitle(w.title),
          Quiet(w.text),
          const SizedBox(height: 14),
          Bar(w.progress, color: w.done ? good : Colors.white),
          if (w.done) ...[
            const SizedBox(height: 10),
            Align(alignment: Alignment.centerRight, child: TextButton(onPressed: () => setState(() => _watch = null), child: const Text('Close'))),
          ],
        ]),
      );
    }
    final v = _version;
    final latest = v?['latest'] as int?, image = v?['image'] as int?;
    if (v == null || latest == null || image == null || latest <= image) return null;
    final can = v['can_update'] == true, byHand = !can || v['needs_unraid'] == true;
    final last = v['last'] as Map?;
    final error = (v['update'] as Map)['error'];
    final failed = error != null
        ? 'The last try stopped: $error. Nothing was changed.'
        : last != null && last['ok'] != true && last['back'] != true && last['to'] == latest
            ? 'Version $latest didn’t work here (${last['message']}), so the server went back to version ${last['from']} by itself.'
            : null;
    final news = [for (final c in v['changes'] as List) if ((c['id'] as int) > ((v['current_change'] as int?) ?? 0)) c as Map];
    return Glass(
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        CardTitle('Version $latest is ready'),
        Quiet('You have $image.${byHand ? ' ${can ? 'This one also changes the parts around the server, so it has to come through Unraid' : 'In Unraid'}: Docker › Palantíri › Force update (not while something converts).' : ''}'),
        if (failed != null) Padding(padding: const EdgeInsets.only(top: 8), child: Text(failed, style: const TextStyle(color: warm, fontSize: 13.5, height: 1.4))),
        for (final c in news) ...[
          const SizedBox(height: 12),
          Text('${c['title']}', style: const TextStyle(fontWeight: FontWeight.w600)),
          for (final i in c['items'] as List) Padding(padding: const EdgeInsets.only(top: 4), child: Quiet('• $i')),
        ],
        if (!byHand) ...[
          const SizedBox(height: 16),
          SizedBox(width: double.infinity, child: FilledButton(onPressed: _sending ? null : _update, child: Text(_sending ? 'Asking the server…' : failed == null ? 'Update' : 'Try again'))),
        ],
      ]),
    );
  }

  Widget? _versionRow() {
    final v = _version;
    final image = v?['image'] as int?;
    if (v == null || image == null) return null;
    final latest = v['latest'] as int?;
    final p = v['previous'] as Map?;
    return Glass(
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        CardTitle('Version $image'),
        Quiet(latest == null
            ? 'Couldn’t check for a newer one.'
            : latest > image
                ? 'Version $latest is ready.'
                : 'The newest one.'),
        const SizedBox(height: 10),
        Wrap(spacing: 8, children: [
          OutlinedButton(onPressed: _checking ? null : _check, child: Text(_checking ? 'Checking…' : 'Check now')),
          if (p != null) OutlinedButton(onPressed: _sending ? null : _goBack, child: Text('Go back to ${p['build']}')),
        ]),
      ]),
    );
  }

  Widget _health(Map<String, dynamic> o) {
    final failed = (o['health'] as Map)['failed_24h'] as int;
    final sys = o['system'] as Map;
    final cpu = (sys['cpu_percent'] as num?)?.toDouble();
    final used = sys['mem_used'] as num?, total = sys['mem_total'] as num?;
    final off = [
      if (o['tmdb'] != true) 'Posters',
      if (o['radarr'] != true) 'Radarr',
      if (o['sonarr'] != true) 'Sonarr',
    ];
    Widget meter(String name, double? share) => Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Quiet(name),
            const SizedBox(height: 2),
            Text(share == null ? '–' : '${(share * 100).round()}%', style: const TextStyle(fontSize: 24, fontWeight: FontWeight.w700)),
            const SizedBox(height: 8),
            Bar(share ?? 0),
          ]),
        );
    return Glass(
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          Container(width: 10, height: 10, decoration: BoxDecoration(shape: BoxShape.circle, color: failed > 0 ? Pal.ember : good)),
          const SizedBox(width: 12),
          Expanded(
            child: Text(failed > 0 ? '${count(failed, 'conversion')} failed in the last day' : 'Everything is running',
                style: const TextStyle(fontSize: 16.5, fontWeight: FontWeight.w600)),
          ),
        ]),
        const SizedBox(height: 6),
        Quiet('Up ${spanText(o['uptime_secs'] as num)}${_version?['image'] != null ? ' · version ${_version!['image']}' : ''}'),
        if (off.isNotEmpty) Text('${off.join(', ')} not set up', style: const TextStyle(color: warm, fontSize: 13.5, height: 1.4)),
        const SizedBox(height: 18),
        Row(children: [
          meter('Processor', cpu == null ? null : cpu / 100),
          const SizedBox(width: 22),
          meter('Memory', used == null || total == null || total == 0 ? null : used / total),
        ]),
        for (final d in (o['disks'] as List).cast<Map>()) ...[
          const SizedBox(height: 18),
          Row(children: [
            Expanded(child: Text('${d['name']}', style: const TextStyle(fontSize: 14.5))),
            Quiet('${sizeText(d['free_bytes'] as num)} free of ${sizeText(d['total_bytes'] as num)}'),
          ]),
          const SizedBox(height: 8),
          Bar((d['total_bytes'] as num) == 0 ? 0 : 1 - (d['free_bytes'] as num) / (d['total_bytes'] as num),
              color: (d['free_bytes'] as num) < 10e9 ? Pal.ember : Colors.white),
        ],
      ]),
    );
  }

  Widget _playing(Map<String, dynamic> o) {
    final watching = (o['watching'] as List).cast<Map>();
    return Glass(
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        const CardTitle('Now playing'),
        if (watching.isEmpty && _streams.isEmpty) const Quiet('Nobody is watching right now.'),
        for (final (i, w) in watching.indexed) ...[
          if (i > 0) const SizedBox(height: 14),
          Text('${w['title']}', maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600)),
          const SizedBox(height: 2),
          Quiet('${w['user']}'),
          if (((w['duration'] as num?) ?? 0) > 0) ...[const SizedBox(height: 8), Bar((w['position'] as num) / (w['duration'] as num))],
        ],
        for (final (i, x) in _streams.indexed) ...[
          if (i > 0 || watching.isNotEmpty) const SizedBox(height: 14),
          Row(children: [
            Expanded(child: Quiet('Converting ${x['file']} for ${x['user']}, ${x['height']}p on ${x['converter']}')),
            const SizedBox(width: 12),
            // Below 1.0 it can't keep up with playing.
            Text(x['speed'] == null ? '…' : '${(x['speed'] as num).toStringAsFixed(1)}×',
                style: TextStyle(fontWeight: FontWeight.w600, color: x['speed'] != null && (x['speed'] as num) < 1.05 ? Pal.ember : Colors.white)),
          ]),
        ],
      ]),
    );
  }

  Widget _working() {
    final p = _proc!;
    final jobs = (p['live'] as List).cast<Map>();
    final waiting = p['queued_count'] as int;
    return Glass(
      onTap: () => _open(const ConvertingPage()),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        const CardTitle('Converting', end: Icon(Icons.chevron_right_rounded, color: Pal.quiet)),
        for (final j in jobs) ...[
          Row(children: [
            Expanded(child: Text(fileName(j['path'] as String), maxLines: 1, overflow: TextOverflow.ellipsis)),
            const SizedBox(width: 12),
            Text('${(j['percent'] as num).round()}%', style: const TextStyle(fontWeight: FontWeight.w600)),
          ]),
          const SizedBox(height: 8),
          Bar((j['percent'] as num) / 100, color: Pal.ember),
          const SizedBox(height: 14),
        ],
        Quiet([
          if (p['paused'] == true) 'Paused' else if (jobs.isEmpty) 'Nothing is being converted',
          if (waiting > 0) '$waiting waiting',
        ].join(' · ').ifEmpty('Nothing else is waiting')),
      ]),
    );
  }

  Widget _library(Map<String, dynamic> o) {
    final c = o['counts'] as Map;
    final scanning = _scan?['scanning'] == true;
    final at = _scan?['last_scan_at'] as String?;
    return Glass(
      child: Row(children: [
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            const Text('Library', style: TextStyle(fontSize: 16.5, fontWeight: FontWeight.w600)),
            const SizedBox(height: 3),
            Quiet('${count(c['films'] as int, 'film')}, ${count(c['shows'] as int, 'show')}, ${count(c['episodes'] as int, 'episode')}${at == null ? '' : '\nLooked through ${agoText(at)}'}'),
          ]),
        ),
        const SizedBox(width: 12),
        OutlinedButton(
          onPressed: scanning ? null : () => order('POST', '/api/library/scan', done: 'Looking for new films and shows.'),
          child: Text(scanning ? 'Scanning…' : 'Scan'),
        ),
      ]),
    );
  }
}

extension on String {
  String ifEmpty(String other) => isEmpty ? other : this;
}
