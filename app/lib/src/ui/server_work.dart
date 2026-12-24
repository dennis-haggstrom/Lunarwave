import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../mine.dart';
import '../session.dart';
import 'server_parts.dart';
import 'theme.dart';
import 'widgets.dart';
import '../words.dart';

// What the server works on, for the Keeper: converting, subtitles,
// cleaning up, and the activity log.

// ---------- converting ----------

class ConvertingPage extends StatefulWidget {
  const ConvertingPage({super.key});

  @override
  State<ConvertingPage> createState() => _ConvertingPageState();
}

class _ConvertingPageState extends State<ConvertingPage> with ServerPolling {
  Map<String, dynamic>? _p;
  bool _history = false;

  @override
  Duration get every => Duration(seconds: (_p?['live'] as List?)?.isNotEmpty ?? false ? 3 : 10);

  @override
  Future<void> load(Session s) async {
    final p = await callServer(s, 'GET', '/api/admin/processing') as Map<String, dynamic>;
    if (mounted) setState(() => _p = p);
  }

  Future<void> _scan() async {
    try {
      final r = await callServer(SessionScope.read(context), 'POST', '/api/admin/processing/scan', timeout: const Duration(minutes: 2)) as Map;
      if (!mounted) return;
      final n = r['queued'] as int;
      tell(context, n == 0 ? tr('No new files.') : tr('{0} added.', [count(n, 'file')]));
      await refresh();
    } catch (e) {
      if (mounted) tell(context, why(e));
    }
  }

  Future<void> _log(Object id) async {
    try {
      final j = await callServer(SessionScope.read(context), 'GET', '/api/admin/processing/jobs/$id') as Map;
      if (mounted) await showLog(context, fileName(j['path'] as String), '${j['log']}');
    } catch (e) {
      if (mounted) tell(context, why(e));
    }
  }

  Future<void> _stop(Map j) async {
    final ok = await confirm(
      context,
      title: tr('Stop converting this?'),
      text: tr('{0} stays as it is. What is done so far is thrown away.', [fileName(j['path'] as String)]),
      yes: tr('Stop'),
      no: tr('Keep going'),
    );
    if (ok && mounted) await order('POST', '/api/admin/processing/jobs/${j['job_id']}/cancel', done: tr('Stopped.'));
  }

  @override
  Widget build(BuildContext context) {
    final p = _p;
    final paused = p?['paused'] == true;
    final live = ((p?['live'] as List?) ?? const []).cast<Map>();
    final queued = ((p?['queued'] as List?) ?? const []).cast<Map>();
    final past = ((p?['history'] as List?) ?? const []).cast<Map>();
    final waiting = (p?['queued_count'] as int?) ?? 0;
    final c = (p?['counts'] as Map?) ?? const {};
    final saved = (c['saved_bytes'] as num?) ?? 0;
    return ServerShell(
      title: tr('Converting'),
      text: tr('Files being made the way you want them.'),
      trouble: trouble,
      loading: p == null,
      onRefresh: refresh,
      children: [
        Wrap(spacing: 8, runSpacing: 8, children: [
          FilledButton.icon(
            onPressed: () => order('POST', '/api/admin/processing/pause', body: {'paused': !paused}, done: paused ? tr('Going again.') : tr('Paused.')),
            icon: Icon(paused ? Icons.play_arrow_rounded : Icons.pause_rounded),
            label: Text(paused ? tr('Resume') : tr('Pause')),
          ),
          OutlinedButton(onPressed: _scan, child: Text(tr('Look for new files'))),
        ]),
        const SizedBox(height: 16),
        Glass(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            CardTitle(tr('Now')),
            if (live.isEmpty) Quiet(paused ? tr('Paused.') : tr('Nothing is being converted.')),
            for (final j in live) ...[
              Row(children: [
                Expanded(child: Text(fileName(j['path'] as String), style: const TextStyle(fontWeight: FontWeight.w600))),
                const SizedBox(width: 12),
                Text('${(j['percent'] as num).toStringAsFixed(1)}%', style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
              ]),
              const SizedBox(height: 4),
              Quiet([
                '${j['step']}',
                if (j['fps'] != null) tr('{0} fps', [(j['fps'] as num).round()]),
                if (j['eta_secs'] != null) tr('{0} left', [spanText(j['eta_secs'] as num)]),
              ].join(' · ')),
              const SizedBox(height: 10),
              Bar((j['percent'] as num) / 100, color: Pal.ember),
              Row(children: [
                TextButton(onPressed: () => _log(j['job_id'] as Object), child: Text(tr('Log'))),
                TextButton(onPressed: () => _stop(j), child: Text(tr('Stop'), style: TextStyle(color: warm))),
              ]),
            ],
            const SizedBox(height: 12),
            Row(children: [
              Expanded(child: Quiet(tr('Files at once'))),
              for (final n in [1, 2, 3, 4])
                Padding(
                  padding: const EdgeInsets.only(left: 6),
                  child: ChoiceChip(
                    label: Text('$n'),
                    showCheckmark: false,
                    selected: p?['workers'] == n,
                    onSelected: (_) => order('POST', '/api/admin/processing/workers', body: {'workers': n}),
                  ),
                ),
            ]),
          ]),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(4, 4, 4, 16),
          child: Quiet(tr('{0} done, {1} skipped, {2} failed · '
              '{3}', [c['done'], c['skipped'], c['failed'], saved >= 0 ? tr('{0} saved', [sizeText(saved)]) : tr('{0} more space used', [sizeText(-saved)])])),
        ),
        Choices<bool>(
          options: {false: tr('Waiting ({0})', [waiting]), true: tr('History')},
          value: _history,
          onPick: (v) => setState(() => _history = v),
        ),
        if (!_history && queued.isEmpty) Quiet(tr('Nothing is waiting.')),
        if (_history && past.isEmpty) Quiet(tr('Nothing yet.')),
        for (final j in _history ? past : queued) _job(j),
        if (!_history && waiting > queued.length) Quiet(tr('and {0} more', [waiting - queued.length])),
      ],
    );
  }

  Widget _job(Map j) {
    final status = j['status'] as String;
    final (name, colour) = switch (status) {
      'done' => (tr('Done'), good),
      'failed' => (tr('Failed'), Pal.ember),
      'skipped' => (tr('Skipped'), Pal.quiet),
      'cancelled' => (tr('Stopped'), Pal.quiet),
      'queued' => (tr('Waiting'), Pal.quiet),
      _ => (status, Pal.quiet),
    };
    final before = j['size_before'] as num?, after = j['size_after'] as num?;
    return Glass(
      padding: const EdgeInsets.fromLTRB(18, 14, 18, 6),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Expanded(child: Text(fileName(j['path'] as String), style: const TextStyle(fontWeight: FontWeight.w600))),
          const SizedBox(width: 12),
          Text(name, style: TextStyle(color: colour, fontSize: 13.5, fontWeight: FontWeight.w600)),
        ]),
        const SizedBox(height: 4),
        Quiet([
          if (j['finished_at'] != null) agoText(j['finished_at'] as String) else tr('added {0}', [agoText(j['created_at'] as String)]),
          if (before != null && after != null) '${sizeText(before)} → ${sizeText(after)}',
          if (j['note'] != null) '${j['note']}',
        ].join(' · ')),
        Wrap(children: [
          TextButton(onPressed: () => _log(j['id'] as Object), child: Text(tr('Log'))),
          if (status == 'queued') ...[
            TextButton(onPressed: () => order('POST', '/api/admin/processing/jobs/${j['id']}/next', done: tr('That one goes next.')), child: Text(tr('Do next'))),
            TextButton(onPressed: () => order('POST', '/api/admin/processing/jobs/${j['id']}/cancel', done: tr('Taken off the queue.')), child: Text(tr('Remove'))),
          ] else
            TextButton(onPressed: () => order('POST', '/api/admin/processing/jobs/${j['id']}/retry', done: tr('Queued again.')), child: Text(tr('Run again'))),
        ]),
      ]),
    );
  }
}

// ---------- subtitles ----------

class ServerSubtitlesPage extends StatefulWidget {
  const ServerSubtitlesPage({super.key});

  @override
  State<ServerSubtitlesPage> createState() => _ServerSubtitlesPageState();
}

class _ServerSubtitlesPageState extends State<ServerSubtitlesPage> with ServerPolling {
  Map<String, dynamic>? _o;
  Map<String, dynamic>? _fixes;
  String _show = 'attention';

  @override
  Duration get every => Duration(seconds: _o?['running'] == true || _fixes?['all_running'] == true || _fixing.isNotEmpty ? 5 : 20);

  Set<String> get _fixing => {
        for (final f in ((_fixes?['items'] as List?) ?? const []).cast<Map>())
          if (f['status'] == 'running') '${f['kind']}/${f['item_id']}',
      };

  @override
  Future<void> load(Session s) async {
    final show = _show;
    final r = await Future.wait([
      callServer(s, 'GET', '/api/admin/subtitles?status=$show', timeout: const Duration(seconds: 30)),
      callServer(s, 'GET', '/api/admin/subtitles/fixes', timeout: const Duration(seconds: 30)),
    ]);
    // Another choice was made meanwhile; its own answer is coming.
    if (!mounted || show != _show) return;
    setState(() {
      _o = r[0] as Map<String, dynamic>;
      _fixes = r[1] as Map<String, dynamic>;
    });
  }

  Future<void> _deep() async {
    final ok = await confirm(
      context,
      title: tr('Clean every subtitle?'),
      text: tr('Goes through every film and episode: takes sound descriptions out, checks spelling and the translation, and turns tracks into SRT. '
          'A bad track is swapped only for a clearly better one. It runs in the background and takes a while.'),
      yes: tr('Start'),
    );
    if (ok && mounted) await order('POST', '/api/admin/subtitles/fix-all?all=true', done: tr('Cleaning every subtitle, one file at a time.'));
  }

  @override
  Widget build(BuildContext context) {
    final o = _o;
    final c = (o?['counts'] as Map?) ?? const {};
    int n(String k) => (c[k] as int?) ?? 0;
    final items = ((o?['items'] as List?) ?? const []).cast<Map>();
    final all = _fixes?['all_running'] == true;
    final fixing = _fixing;
    final recent = ((_fixes?['items'] as List?) ?? const []).cast<Map>().take(20);
    return ServerShell(
      title: tr('Subtitles'),
      text: tr('English and Swedish, one of each, for everything.'),
      trouble: trouble,
      loading: o == null,
      onRefresh: refresh,
      children: [
        Wrap(spacing: 8, runSpacing: 8, children: [
          if (all)
            FilledButton(
              onPressed: () => order('POST', '/api/admin/subtitles/fix-stop', done: tr('Stops after the one it is on.')),
              child: Text(tr('Stop fixing')),
            )
          else ...[
            FilledButton(
              onPressed: () => order('POST', '/api/admin/subtitles/fix-all', done: tr('Fixing everything that needs it, one at a time.')),
              child: Text(tr('Fix all')),
            ),
            OutlinedButton(onPressed: _deep, child: Text(tr('Clean every subtitle'))),
          ],
          OutlinedButton(
            onPressed: o?['running'] == true ? null : () => order('POST', '/api/admin/subtitles/check', done: tr('Checking every film and episode.')),
            child: Text(o?['running'] == true ? tr('Checking…') : tr('Check again')),
          ),
        ]),
        const SizedBox(height: 18),
        if (_fixes?['opensubtitles'] == false)
          Padding(
            padding: EdgeInsets.only(bottom: 14),
            child: Quiet(tr('OpenSubtitles isn’t set up, so missing subtitles can only come from files next to the videos.')),
          ),
        Choices<String>(
          options: {
            'attention': tr('Needs attention {0}', [n('missing') + n('problem') + n('embed')]),
            'missing': tr('Missing {0}', [n('missing')]),
            'problem': tr('Problems {0}', [n('problem')]),
            'embed': tr('To embed {0}', [n('embed')]),
            'ok': tr('Done {0}', [n('ok')]),
          },
          value: _show,
          onPick: (v) {
            setState(() => _show = v);
            refresh();
          },
        ),
        if (n('waiting') > 0) Padding(padding: const EdgeInsets.only(bottom: 12), child: Quiet(tr('{0} not checked yet.', [n('waiting')]))),
        if (items.isEmpty) Quiet(tr('Nothing here.')),
        for (final x in items) _item(x, fixing.contains('${x['kind']}/${x['id']}')),
        if (items.length >= 500) Quiet(tr('Showing the first 500.')),
        if (recent.isNotEmpty) Heading(tr('Recent fixes')),
        for (final f in recent)
          Glass(
            onTap: () => showLog(context, fileName(f['path'] as String), '${f['log']}'),
            padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 14),
            child: Row(children: [
              Expanded(
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Text(fileName(f['path'] as String), maxLines: 1, overflow: TextOverflow.ellipsis),
                  const SizedBox(height: 2),
                  Quiet(agoText((f['finished_at'] ?? f['started_at']) as String)),
                ]),
              ),
              const SizedBox(width: 12),
              Text(
                switch (f['status']) {
                  'running' => tr('Fixing…'),
                  'done' => tr('Fixed'),
                  'missing' => tr('Still missing'),
                  'skipped' => tr('Skipped'),
                  'failed' => tr('Failed'),
                  final s => '$s',
                },
                style: TextStyle(fontSize: 13.5, fontWeight: FontWeight.w600, color: f['status'] == 'done' ? good : f['status'] == 'failed' ? Pal.ember : Pal.quiet),
              ),
            ]),
          ),
      ],
    );
  }

  Widget _item(Map x, bool fixing) {
    final tracks = (x['tracks'] as List).cast<Map>();
    final problems = (x['problems'] as List).join(' · ');
    return Glass(
      padding: const EdgeInsets.all(14),
      child: Row(children: [
        SmallPoster(x['poster_url'] as String?),
        const SizedBox(width: 14),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            // A removed film stays listed until the next check, without its name.
            Text((x['title'] as String).trim().isEmpty ? tr('Removed from the library') : x['title'] as String, style: const TextStyle(fontWeight: FontWeight.w600)),
            if (problems.isNotEmpty) Padding(padding: const EdgeInsets.only(top: 3), child: Text(problems, style: const TextStyle(color: warm, fontSize: 13, height: 1.35))),
            const SizedBox(height: 3),
            Quiet(tracks.isEmpty
                ? tr('No subtitles at all')
                : [
                    for (final t in tracks)
                      '${((t['language'] as String?) ?? '?').toUpperCase()}${t['forced'] == true ? tr(' forced') : ''}${t['sdh'] == true ? ' SDH' : ''}${t['image'] == true ? tr(' picture') : ''}${t['embedded'] == true ? '' : tr(' (file)')}',
                  ].join(', ')),
          ]),
        ),
        if (x['status'] != 'ok') ...[
          const SizedBox(width: 10),
          OutlinedButton(
            onPressed: fixing ? null : () => order('POST', '/api/admin/subtitles/fix/${x['kind']}/${x['id']}', done: tr('Fixing the subtitles.')),
            child: Text(fixing ? tr('Fixing…') : tr('Fix')),
          ),
        ],
      ]),
    );
  }
}

// ---------- clean up ----------

/// Suggestions only: nothing goes until the Keeper picks it and says yes.
class CleanUpPage extends StatefulWidget {
  const CleanUpPage({super.key});

  @override
  State<CleanUpPage> createState() => _CleanUpPageState();
}

class _CleanUpPageState extends State<CleanUpPage> with ServerPolling {
  Map<String, dynamic>? _r;
  int _months = 6;
  final Set<int> _picked = {};
  String? _removing;

  @override
  Duration get every => const Duration(minutes: 1);

  @override
  Future<void> load(Session s) async {
    final months = _months;
    final r = await callServer(s, 'GET', '/api/admin/cleanup?months=$months', timeout: const Duration(seconds: 30)) as Map<String, dynamic>;
    if (!mounted || months != _months) return;
    setState(() {
      _r = r;
      // A film that is no longer suggested can't stay picked unseen.
      final ids = {for (final f in r['films'] as List) f['id'] as int};
      _picked.retainAll(ids);
    });
  }

  List<Map> get _films => ((_r?['films'] as List?) ?? const []).cast<Map>();

  static int _size(Iterable<Map> l) => l.fold(0, (t, f) => t + (f['size_bytes'] as int));

  Future<void> _remove() async {
    final months = _months;
    final films = [for (final f in _films) if (_picked.contains(f['id'])) f];
    if (films.isEmpty) return;
    final names = films.take(8).map((f) => '${f['title']}').join(', ');
    final ok = await confirm(
      context,
      title: tr('Remove {0}?', [films.length == 1 ? films.first['title'] : count(films.length, 'film')]),
      text: tr('{0}'
          '{1} in all. Radarr deletes the files and won’t download them again until someone requests them. '
          'Files Radarr doesn’t know go to the recycle bin if you have one, otherwise they are deleted.', [films.length == 1 ? '' : '$names${films.length > 8 ? tr(' and {0} more', [films.length - 8]) : ''}.\n\n', sizeText(_size(films))]),
      warning: tr('This can’t be undone here.'),
      yes: tr('Remove'),
      no: films.length == 1 ? tr('Keep it') : tr('Keep them'),
    );
    if (!ok || !mounted) return;
    final s = SessionScope.read(context);
    var gone = 0, freed = 0, binned = 0;
    final left = <String>[];
    for (final (i, f) in films.indexed) {
      // Leaving the page stops it after the film it is on.
      if (!mounted) return;
      setState(() => _removing = tr('Removing {0} of {1}…', [i + 1, films.length]));
      try {
        final x = await callServer(s, 'POST', '/api/admin/cleanup/remove',
            body: {'id': f['id'], 'added_at': f['added_at'], 'months': months}, timeout: const Duration(minutes: 2)) as Map;
        gone++;
        x['files'] == 'recycle bin' ? binned += f['size_bytes'] as int : freed += f['size_bytes'] as int;
      } catch (e) {
        left.add('${f['title']}: ${why(e)}');
      }
    }
    if (!mounted) return;
    setState(() {
      _removing = null;
      _picked.clear();
    });
    if (gone > 0) tell(context, tr('{0} removed{1}{2}.', [count(gone, 'film'), freed > 0 ? tr(', {0} freed', [sizeText(freed)]) : '', binned > 0 ? tr(', {0} in the recycle bin until you empty it', [sizeText(binned)]) : '']));
    if (left.isNotEmpty) unawaited(showLog(context, tr('Not removed'), left.join('\n')));
    await refresh();
  }

  @override
  Widget build(BuildContext context) {
    final r = _r;
    final films = _films;
    final kept = ((r?['kept'] as List?) ?? const []).cast<Map>();
    final since = r?['tracking_since'] as String?;
    // Palantíri can't know about films watched before it kept track.
    final young = since != null && DateTime.now().difference(DateTime.tryParse(since) ?? DateTime(2000)).inDays < _months * 30.4;
    final picked = [for (final f in films) if (_picked.contains(f['id'])) f];
    final lists = (r?['on_lists'] as int?) ?? 0;
    return ServerShell(
      title: tr('Clean up'),
      text: tr('Films nobody has watched for a while, biggest first.'),
      trouble: trouble,
      loading: r == null,
      onRefresh: refresh,
      bottom: picked.isEmpty && _removing == null
          ? null
          : SafeArea(
              child: Padding(
                padding: const EdgeInsets.fromLTRB(20, 10, 20, 12),
                child: FilledButton(
                  onPressed: _removing == null ? _remove : null,
                  child: Text(_removing ?? tr('Remove {0}, {1}', [count(picked.length, 'film'), sizeText(_size(picked))])),
                ),
              ),
            ),
      children: [
        Choices<int>(
          options: {3: tr('3 months'), 6: tr('6 months'), 12: tr('1 year'), 24: tr('2 years')},
          value: _months,
          onPick: (v) {
            // Not while films are going: their list would change underneath.
            if (_removing != null) return;
            setState(() {
              _months = v;
              _picked.clear();
            });
            refresh();
          },
        ),
        if (young)
          Glass(
            child: Quiet(tr('Look before you remove. Palantíri has only kept track of watching since {0}. '
                'A film you saw in Jellyfin before that says “Not watched here”.', [dayText(since)])),
          ),
        if (films.isEmpty)
          Quiet(tr('Nothing to suggest.{0}', [r?['first_from'] == null ? '' : tr(' The first film can show up here on {0}.', [dayText(r!['first_from'] as String)])]))
        else
          Row(children: [
            Expanded(child: Quiet('${count(films.length, 'film')}, ${sizeText(_size(films))}')),
            TextButton(
              onPressed: _removing != null
                  ? null
                  : () => setState(() => picked.length == films.length ? _picked.clear() : _picked.addAll([for (final f in films) f['id'] as int])),
              child: Text(picked.length == films.length ? tr('Select none') : tr('Select all')),
            ),
          ]),
        const SizedBox(height: 6),
        for (final f in films)
          _film(
            f,
            pickable: true,
            end: TextButton(onPressed: _removing != null ? null : () => order('PUT', '/api/admin/cleanup/keep/${f['id']}', done: tr('Kept. It won’t be suggested again.')), child: Text(tr('Keep'))),
          ),
        if (lists > 0)
          Padding(
            padding: const EdgeInsets.only(top: 6),
            child: Quiet(tr('{0} left out because someone has saved {1} in My list.', [count(lists, 'more film is', 'more films are'), tr(lists == 1 ? 'it' : 'them')])),
          ),
        if (kept.isNotEmpty) Heading(tr('Films you keep')),
        for (final f in kept)
          _film(f, end: TextButton(onPressed: () => order('DELETE', '/api/admin/cleanup/keep/${f['id']}'), child: Text(tr('Suggest again')))),
      ],
    );
  }

  Widget _film(Map f, {bool pickable = false, required Widget end}) {
    final id = f['id'] as int;
    final last = f['last_watched'] as String?;
    void flip() => setState(() => _picked.contains(id) ? _picked.remove(id) : _picked.add(id));
    return Glass(
      onTap: pickable && _removing == null ? flip : null,
      padding: const EdgeInsets.fromLTRB(8, 10, 8, 10),
      child: Row(children: [
        if (pickable) Checkbox(value: _picked.contains(id), onChanged: _removing == null ? (_) => flip() : null) else const SizedBox(width: 8),
        SmallPoster(f['poster_url'] as String?),
        const SizedBox(width: 14),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text('${f['title']}${f['year'] == null ? '' : ' (${f['year']})'}', style: const TextStyle(fontWeight: FontWeight.w600)),
            const SizedBox(height: 3),
            Quiet(tr('{0}\n'
                '{1}\n'
                'Here since {2}', [sizeText(f['size_bytes'] as int), last == null ? tr('Not watched here') : tr('Last watched {0}{1}', [dayText(last), f['last_by'] == null ? '' : tr(' by {0}', [f['last_by']])]), dayText(f['here_since'] as String)])),
          ]),
        ),
        end,
      ]),
    );
  }
}

// ---------- activity ----------

class ActivityPage extends StatefulWidget {
  const ActivityPage({super.key});

  @override
  State<ActivityPage> createState() => _ActivityPageState();
}

class _ActivityPageState extends State<ActivityPage> with ServerPolling {
  static const _page = 100;
  static Map<String, String> get _kinds => {
    '': tr('Everything'),
    'alert': tr('Problems'),
    'signin': tr('Sign-ins'),
    'request': tr('Requests'),
    'arrived': tr('Arrivals'),
    'convert': tr('Conversions'),
    'subtitles': tr('Subtitles'),
    'update': tr('Updates'),
    'scan': tr('Scans'),
    'health': tr('Health'),
    'app': tr('App problems'),
    'bug': tr('Bug reports'),
    'backup': tr('Backups'),
  };
  static const _icons = {
    'signin': Icons.login_rounded,
    'request': Icons.add_rounded,
    'arrived': Icons.star_rounded,
    'convert': Icons.sync_rounded,
    'subtitles': Icons.subtitles_rounded,
    'update': Icons.system_update_rounded,
    'scan': Icons.search_rounded,
    'health': Icons.favorite_rounded,
    'app': Icons.phone_android_rounded,
    'bug': Icons.bug_report_rounded,
    'backup': Icons.save_rounded,
  };

  List<Map<String, dynamic>>? _rows;
  String _kind = '';
  String _q = '';
  bool _more = false;
  bool _older = false;
  Timer? _typing;

  @override
  Duration get every => const Duration(seconds: 15);

  @override
  void dispose() {
    _typing?.cancel();
    super.dispose();
  }

  String get _path => '/api/admin/activity?limit=$_page${_kind.isEmpty ? '' : '&kind=$_kind'}${_q.isEmpty ? '' : '&q=${Uri.encodeQueryComponent(_q)}'}';

  @override
  Future<void> load(Session s) async {
    final path = _path;
    final top = (await callServer(s, 'GET', path) as List).cast<Map<String, dynamic>>();
    if (!mounted || path != _path) return;
    setState(() {
      final had = _rows;
      // Older ones that were asked for stay below the newest, unless so much
      // happened that there would be a hole in between.
      final last = top.isEmpty ? 0 : top.last['id'] as int;
      final keep = had != null && top.length == _page && had.any((e) => e['id'] == last);
      _rows = [...top, if (keep) ...had.where((e) => (e['id'] as int) < last)];
      if (!keep) _more = top.length == _page;
    });
  }

  Future<void> _loadOlder() async {
    final path = _path;
    setState(() => _older = true);
    try {
      final l = (await callServer(SessionScope.read(context), 'GET', '$path&before=${_rows!.last['id']}') as List).cast<Map<String, dynamic>>();
      if (mounted && path == _path) {
        setState(() {
          final last = _rows!.last['id'] as int;
          _rows = [..._rows!, ...l.where((e) => (e['id'] as int) < last)];
          _more = l.length == _page;
        });
      }
    } catch (e) {
      if (mounted) tell(context, why(e));
    }
    if (mounted) setState(() => _older = false);
  }

  void _find(VoidCallback change) {
    setState(() {
      change();
      _rows = null;
    });
    refresh();
  }

  @override
  Widget build(BuildContext context) {
    final rows = _rows;
    return ServerShell(
      title: tr('Activity'),
      text: tr('Everything the server did, newest first.'),
      trouble: trouble,
      loading: false,
      onRefresh: refresh,
      children: [
        TvField(
          decoration: InputDecoration(labelText: tr('Search'), prefixIcon: Icon(Icons.search_rounded, color: Pal.quiet)),
          onChanged: (v) {
            _typing?.cancel();
            _typing = Timer(const Duration(milliseconds: 350), () {
              if (mounted && v.trim() != _q) _find(() => _q = v.trim());
            });
          },
        ),
        const SizedBox(height: 14),
        Choices<String>(options: _kinds, value: _kind, onPick: (v) => _find(() => _kind = v)),
        if (rows == null && trouble == null) const Padding(padding: EdgeInsets.all(48), child: Center(child: CircularProgressIndicator())),
        if (rows != null && rows.isEmpty) Quiet(tr('Nothing here.')),
        for (final e in rows ?? const <Map<String, dynamic>>[]) _row(e),
        if (_more && rows != null)
          Center(child: TextButton(onPressed: _older ? null : _loadOlder, child: Text(_older ? tr('Loading…') : tr('Older')))),
      ],
    );
  }

  Widget _row(Map<String, dynamic> e) {
    final alert = e['level'] == 'alert';
    // The first line says what happened; the rest is for whoever wants it.
    final lines = (e['text'] as String).split('\n');
    return Glass(
      onTap: lines.length > 1 ? () => showLog(context, lines.first, lines.skip(1).join('\n')) : null,
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 13),
      child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Icon(alert ? Icons.error_outline_rounded : _icons[e['kind']] ?? Icons.circle_outlined, size: 20, color: alert ? Pal.ember : Pal.quiet),
        const SizedBox(width: 14),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(lines.first, style: const TextStyle(fontSize: 14.5, height: 1.35)),
            const SizedBox(height: 2),
            Quiet('${agoText(e['at'] as String)}${lines.length > 1 ? tr(' · tap for details') : ''}'),
          ]),
        ),
      ]),
    );
  }
}
