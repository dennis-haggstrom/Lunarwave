import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../mine.dart';
import '../server_update.dart';
import '../session.dart';
import '../versions.dart';
import 'account.dart' show PeoplePage;
import 'livetv.dart' show showLiveTvSettings;
import 'manage.dart';
import 'new_version.dart';
import 'server_parts.dart';
import 'server_work.dart';
import 'theme.dart';
import 'wave.dart';
import '../words.dart';
import 'screen_scale.dart';

/// The Admin's server from the phone: how it is doing, who is watching,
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
  List<NewVersion> _new = const [];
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
      NewVersion.all(s),
    ]);
    if (!mounted) return;
    setState(() {
      _o = r[0] as Map<String, dynamic>;
      _proc = r[1] as Map<String, dynamic>;
      _scan = r[2] as Map<String, dynamic>;
      _streams = (r[3] as List).cast<Map<String, dynamic>>();
      _new = r[4] as List<NewVersion>;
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
        ? tr('Couldn’t check right now.')
        : latest > image
            ? tr('Version {0} is ready.', [latest])
            : tr('You have the newest version.'));
  }

  /// What a restart interrupts right now.
  String? get _interrupts {
    final people = [(_o?['watching'] as List?)?.length ?? 0, _streams.length].reduce((a, b) => a > b ? a : b);
    final jobs = (_proc?['live'] as List?)?.length ?? 0;
    final l = [
      if (people > 0) tr('{0} watching and will be interrupted.', [count(people, 'person is', 'people are')]),
      if (jobs > 0) tr('{0} being converted and will start over from the beginning.', [count(jobs, 'file is', 'files are')]),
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
      title: tr('Update to version {0}?', [v['latest']]),
      text: tr('The new version is downloaded first. Then the server is away for about a minute while it restarts. '
          'If the new version doesn’t work, version {0} comes back by itself.', [v['image']]),
      warning: _interrupts,
      yes: tr('Update'),
      no: tr('Not now'),
    );
    if (ok && mounted) await _change('/api/admin/update');
  }

  Future<void> _goBack() async {
    final v = _version!;
    final p = v['previous'] as Map;
    final since = p['since'] as String?;
    final undone = p['old_data'] != true
        ? null
        : tr('Version {0} can’t read the database as it is now, so the copy from {1} is put back. '
            'Everything since then is undone: what people watched, new requests, new people and changed settings. '
            'Films and shows are not touched, and today’s database is kept in the backups folder.', [p['build'], since == null ? tr('before the update') : dayText(since)]);
    final ok = await confirm(
      context,
      title: tr('Go back to version {0}?', [p['build']]),
      text: tr('The server is away for about a minute while it restarts.{0}', [undone == null ? tr(' Everything people watched and changed is kept.') : '']),
      warning: [?undone, ?_interrupts].join('\n\n').trim().isEmpty ? null : [?undone, ?_interrupts].join('\n\n'),
      yes: tr('Go back'),
      no: tr('Stay on {0}', [v['image']]),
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
      title: tr('Your server'),
      text: tr('How it is doing, and what it is working on.'),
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
          if (_new.isNotEmpty) _versions(),
          ServerTile(
            icon: Icons.subtitles_rounded,
            title: tr('Subtitles'),
            text: tr('What is missing or wrong, and fixing it.'),
            onTap: () => _open(const ServerSubtitlesPage()),
          ),
          ServerTile(
            icon: Icons.checklist_rounded,
            title: tr('Manage'),
            text: tr('Every film and show, and where it is'),
            onTap: () => _open(const ManagePage()),
          ),
          ServerTile(
            icon: Icons.cleaning_services_rounded,
            title: tr('Clean up'),
            text: tr('Films nobody has watched for a while, biggest first.'),
            onTap: () => _open(const CleanUpPage()),
          ),
          ServerTile(
            icon: Icons.history_rounded,
            title: tr('Activity'),
            text: tr('Everything the server did, problems too.'),
            onTap: () => _open(const ActivityPage()),
          ),
          ServerTile(
            icon: Icons.group_rounded,
            title: tr('People'),
            text: tr('{0} can sign in here.', [count((o['counts'] as Map)['people'] as int, 'person', 'people')]),
            onTap: () => _open(const PeoplePage()),
          ),
          ServerTile(
            icon: Icons.live_tv_rounded,
            title: tr('Live TV'),
            text: tr('{0} channels. Your provider and its groups.', [(o['counts'] as Map)['channels']]),
            onTap: () => showLiveTvSettings(context),
          ),
          _library(o),
          ?_versionRow(),
          Padding(
            padding: EdgeInsets.fromLTRB(4, 8, 4, 0),
            child: Quiet(tr('Flows, libraries and the sound and HDR checks are on the server’s web page.')),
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
            Align(alignment: Alignment.centerRight, child: TextButton(onPressed: () => setState(() => _watch = null), child: Text(tr('Close')))),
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
        ? tr('The last try stopped: {0}. Nothing was changed.', [error])
        : last != null && last['ok'] != true && last['back'] != true && last['to'] == latest
            ? tr('Version {0} didn’t work here ({1}), so the server went back to version {2} by itself.', [latest, last['message'], last['from']])
            : null;
    final news = [for (final c in v['changes'] as List) if ((c['id'] as int) > ((v['current_change'] as int?) ?? 0)) newsWords((c as Map).cast())];
    return Glass(
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        CardTitle(tr('Version {0} is ready', [latest])),
        Quiet(tr('You have {0}.{1}', [image, byHand ? tr(' {0}: Docker › Lunarwave › Force update (not while something converts).', [can ? tr('This one also changes the parts around the server, so it has to come through Unraid') : tr('In Unraid')]) : ''])),
        if (failed != null) Padding(padding: const EdgeInsets.only(top: 8), child: Text(failed, style: const TextStyle(color: warm, fontSize: 13.5, height: 1.4))),
        for (final c in news) ...[
          const SizedBox(height: 12),
          Text('${c['title']}', style: const TextStyle(fontWeight: FontWeight.w600)),
          for (final i in c['items'] as List) Padding(padding: const EdgeInsets.only(top: 4), child: Quiet('• $i')),
        ],
        if (!byHand) ...[
          const SizedBox(height: 16),
          SizedBox(width: double.infinity, child: FilledButton(onPressed: _sending ? null : _update, child: Text(_sending ? tr('Asking the server…') : failed == null ? tr('Update') : tr('Try again')))),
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
        CardTitle(tr('Version {0}', [image])),
        Quiet(latest == null
            ? tr('Couldn’t check for a newer one.')
            : latest > image
                ? tr('Version {0} is ready.', [latest])
                : tr('The newest one.')),
        const SizedBox(height: 10),
        Wrap(spacing: 8, children: [
          OutlinedButton(onPressed: _checking ? null : _check, child: Text(_checking ? tr('Checking…') : tr('Check now'))),
          if (p != null) OutlinedButton(onPressed: _sending ? null : _goBack, child: Text(tr('Go back to {0}', [p['build']]))),
        ]),
      ]),
    );
  }

  Widget _health(Map<String, dynamic> o) {
    final failed = (o['health'] as Map)['failed_24h'] as int;
    final refused = (o['counts'] as Map?)?['requests_failed'] as int? ?? 0;
    final wrong = failed > 0 || refused > 0;
    final sys = o['system'] as Map;
    final cpu = (sys['cpu_percent'] as num?)?.toDouble();
    final used = sys['mem_used'] as num?, total = sys['mem_total'] as num?;
    final off = [
      if (o['tmdb'] != true) tr('Posters'),
      if (o['radarr'] != true) 'Radarr',
      if (o['sonarr'] != true) 'Sonarr',
    ];
    Widget meter(String name, double? share) => Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Quiet(name),
            const SizedBox(height: 2),
            Text(share == null ? '–' : '${(share * 100).round()}%', style: const TextStyle(fontFamily: 'Outfit', fontSize: 24, fontWeight: FontWeight.w600)),
            const SizedBox(height: 8),
            Bar(share ?? 0),
          ]),
        );
    return Column(children: [
      // All is calm: the sea. Something failed: the same, with what.
      Padding(
        padding: const EdgeInsets.only(bottom: 10),
        child: ClipRRect(
          borderRadius: BorderRadius.circular(Pal.radius),
          child: SizedBox(
            height: 200,
            child: Stack(fit: StackFit.expand, children: [
              const MoonSea(moon: Alignment(.62, -.42), radius: 40, horizon: .7),
              const DecoratedBox(decoration: FadeBox(gradient: SoftFade(colors: [Color(0xB308090D), Color(0x0008090D)], stops: [0, .75]))),
              Padding(
                padding: const EdgeInsets.all(24),
                child: Column(mainAxisAlignment: MainAxisAlignment.end, crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Text(wrong ? tr('Needs a look') : tr('All is calm'),
                      style: const TextStyle(fontFamily: 'Outfit', fontSize: 34, fontWeight: FontWeight.w600, letterSpacing: -0.6)),
                  const SizedBox(height: 4),
                  Text([if (failed > 0) tr('{0} failed in the last day', [count(failed, 'conversion')]), if (refused > 0) tr('{0} couldn’t be sent, see Discover', [count(refused, 'request')]), if (!wrong) tr('Everything is running')].join(' · '),
                      style: TextStyle(color: wrong ? Pal.amber : Pal.soft, fontSize: 15, fontWeight: FontWeight.w500)),
                ]),
              ),
            ]),
          ),
        ),
      ),
      Glass(
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Quiet(tr('Up {0}{1}', [spanText(o['uptime_secs'] as num), _version?['image'] != null ? tr(' · version {0}', [_version!['image']]) : ''])),
        if (off.isNotEmpty) Text(tr('{0} not set up', [off.join(', ')]), style: const TextStyle(color: warm, fontSize: 13.5, height: 1.4)),
        const SizedBox(height: 18),
        Row(children: [
          meter(tr('Processor'), cpu == null ? null : cpu / 100),
          const SizedBox(width: 22),
          meter(tr('Memory'), used == null || total == null || total == 0 ? null : used / total),
        ]),
        for (final d in (o['disks'] as List).cast<Map>()) ...[
          const SizedBox(height: 18),
          // Below each other when large text needs it.
          SizedBox(width: double.infinity, child: Wrap(alignment: WrapAlignment.spaceBetween, crossAxisAlignment: WrapCrossAlignment.center, spacing: 12, runSpacing: 2, children: [
            Text(tr(d['name'] as String), style: const TextStyle(fontSize: 14.5)),
            Quiet(tr('{0} free of {1}', [sizeText(d['free_bytes'] as num), sizeText(d['total_bytes'] as num)])),
          ])),
          const SizedBox(height: 8),
          Bar((d['total_bytes'] as num) == 0 ? 0 : 1 - (d['free_bytes'] as num) / (d['total_bytes'] as num),
              color: (d['free_bytes'] as num) < 10e9 ? Pal.amber : null),
        ],
      ]),
      ),
    ]);
  }

  Widget _playing(Map<String, dynamic> o) {
    final watching = (o['watching'] as List).cast<Map>();
    return Glass(
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        CardTitle(tr('Now playing')),
        if (watching.isEmpty && _streams.isEmpty) Quiet(tr('Nobody is watching right now.')),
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
            Expanded(child: Quiet(tr('Converting {0} for {1}, {2}p on {3}', [x['file'], x['user'], x['height'], x['converter']]))),
            const SizedBox(width: 12),
            // Below 1.0 it can't keep up with playing.
            Text(x['speed'] == null ? '…' : '${(x['speed'] as num).toStringAsFixed(1)}×',
                style: TextStyle(fontWeight: FontWeight.w600, color: x['speed'] != null && (x['speed'] as num) < 1.05 ? Pal.amber : Colors.white)),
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
        CardTitle(tr('Converting'), end: Icon(Icons.chevron_right_rounded, color: Pal.quiet)),
        for (final j in jobs) ...[
          Row(children: [
            Expanded(child: Text(fileName(j['path'] as String), maxLines: 1, overflow: TextOverflow.ellipsis)),
            const SizedBox(width: 12),
            Text('${(j['percent'] as num).round()}%', style: const TextStyle(fontWeight: FontWeight.w600)),
          ]),
          const SizedBox(height: 8),
          Bar((j['percent'] as num) / 100),
          const SizedBox(height: 14),
        ],
        Quiet([
          if (p['paused'] == true) tr('Paused') else if (jobs.isEmpty) tr('Nothing is being converted'),
          if (waiting > 0) tr('{0} waiting', [waiting]),
        ].join(' · ').ifEmpty(tr('Nothing else is waiting'))),
      ]),
    );
  }

  /// Converted films and episodes: the first few, and the way to the rest.
  Widget _versions() => Glass(
        onTap: () => _open(const NewVersionsPage()),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          CardTitle(tr('New versions'), end: const Icon(Icons.chevron_right_rounded, color: Pal.quiet)),
          for (final v in _new.take(4)) VersionRow(v),
          if (_new.length > 4) Padding(padding: const EdgeInsets.only(top: 6), child: Quiet(tr('and {0} more', [_new.length - 4]))),
        ]),
      );

  Widget _library(Map<String, dynamic> o) {
    final c = o['counts'] as Map;
    final scanning = _scan?['scanning'] == true;
    final at = _scan?['last_scan_at'] as String?;
    return Glass(
      child: Row(children: [
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(tr('Library'), style: TextStyle(fontSize: 16.5, fontWeight: FontWeight.w600)),
            const SizedBox(height: 3),
            Quiet('${count(c['films'] as int, 'film')}, ${count(c['shows'] as int, 'show')}, ${count(c['episodes'] as int, 'episode')}${at == null ? '' : tr('\nLooked through {0}', [agoText(at)])}'),
          ]),
        ),
        const SizedBox(width: 12),
        OutlinedButton(
          onPressed: scanning ? null : () => order('POST', '/api/library/scan', done: tr('Looking for new films and shows.')),
          child: Text(scanning ? tr('Scanning…') : tr('Scan')),
        ),
      ]),
    );
  }
}

extension on String {
  String ifEmpty(String other) => isEmpty ? other : this;
}
