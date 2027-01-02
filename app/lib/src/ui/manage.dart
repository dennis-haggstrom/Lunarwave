import 'package:material_ui/material_ui.dart';

import '../mine.dart';
import '../session.dart';
import '../words.dart';
import 'server_parts.dart';
import 'theme.dart';

// Every film and show Radarr and Sonarr have, where each one is, what is
// stuck on the way, and the choices per title.

String _state(String s) => switch (s) {
      'stuck' => tr('Stuck'),
      'downloading' => tr('Downloading'),
      'converting' => tr('Being converted'),
      'waiting' => tr('Waiting to be converted'),
      'checking' => tr('Being checked'),
      'searching' => tr('Not found yet'),
      'unreleased' => tr('Not out yet'),
      'done' => tr('Done'),
      _ => tr('Not followed'),
    };

const _groups = <String, List<String>?>{
  'all': null,
  'moving': ['stuck', 'downloading', 'converting', 'waiting', 'checking'],
  'searching': ['searching'],
  'unreleased': ['unreleased'],
  'done': ['done'],
  'off': ['off'],
};

String _name(String arr) => arr == 'radarr' ? 'Radarr' : 'Sonarr';

String _line(Map t) {
  final state = t['state'] as String;
  final at = DateTime.tryParse('${t['date'] ?? ''}');
  final date = at != null && at.isAfter(DateTime.now()) ? dayText(t['date'] as String) : '';
  return [
    state == 'downloading' ? tr('Downloading {0}', ['${(((t['progress'] as num?) ?? 0) * 100).round()}%']) : _state(state),
    if (state == 'unreleased') date,
    if (((t['aired'] as int?) ?? 0) > 0) tr('{0} of {1} episodes', [t['have'] ?? 0, t['aired']]),
    if (state == 'done' && date.isNotEmpty) tr('next episode {0}', [date]),
    if (state != 'off' && t['monitored'] != true) tr('Not followed'),
    '${t['quality'] ?? ''}',
    if (t['requested_by'] != null) tr('asked for by {0}', [t['requested_by']]),
  ].where((s) => s.isNotEmpty).join(' · ');
}

class ManagePage extends StatefulWidget {
  const ManagePage({super.key});

  @override
  State<ManagePage> createState() => _ManagePageState();
}

class _ManagePageState extends State<ManagePage> with ServerPolling {
  Map<String, dynamic>? _o;
  String _show = 'all';
  String _search = '';
  /// A long library is shown a part at a time.
  int _most = 60;

  @override
  Duration get every => const Duration(seconds: 20);

  @override
  Future<void> load(Session s) async {
    final o = await callServer(s, 'GET', '/api/admin/manage', timeout: const Duration(seconds: 60)) as Map<String, dynamic>;
    if (mounted) setState(() => _o = o);
  }

  List<Map> _list(String key) => ((_o?[key] as List?) ?? const []).cast<Map>();

  Future<void> _fix(Map x, String action) async {
    final body = <String, Object?>{'key': x['key'], 'action': action};
    var done = tr('Asked to try again.');
    if (action == 'remove') {
      final queued = '${x['key']}'.split(':')[1] == 'queue';
      final another = queued
          ? await showDialog<bool>(context: context, builder: (ctx) => _RemoveDialog('${x['file']}'))
          : await confirm(context, title: tr('Remove this download?'), text: '${x['file']}\n\n${tr('The file goes to the recycle bin, or is deleted if there is none.')}', yes: tr('Remove'))
              ? false
              : null;
      if (another == null) return;
      body['another'] = another;
      done = tr('Removed');
    } else if (action == 'pick') {
      final picked = await showDialog<Map<String, Object?>>(context: context, builder: (ctx) => _PickDialog(x, [for (final t in _list('titles')) if (t['arr'] == x['arr']) t]));
      if (picked == null) return;
      body.addAll(picked);
      done = tr('Importing.');
    }
    if (mounted) await order('POST', '/api/admin/manage/stuck', body: body, done: done, timeout: const Duration(minutes: 2));
  }

  Future<void> _open(Map t) async {
    final path = '/api/admin/manage/${t['arr']}/${t['id']}';
    final Map<String, dynamic> d;
    try {
      d = await callServer(SessionScope.read(context), 'GET', path, timeout: const Duration(seconds: 30)) as Map<String, dynamic>;
    } catch (e) {
      if (mounted) tell(context, why(e));
      return;
    }
    if (!mounted) return;
    final body = await showDialog<Map<String, Object?>>(context: context, builder: (ctx) => _TitleDialog(d, show: t['arr'] == 'sonarr'));
    if (body == null || !mounted) return;
    await order('POST', path, body: body, done: body['search'] == true ? tr('Searching.') : tr('Saved.'));
  }

  @override
  Widget build(BuildContext context) {
    final o = _o;
    final titles = _list('titles');
    final states = _groups[_show];
    final words = _search.trim().toLowerCase();
    final shown = [
      for (final t in titles)
        if ((states == null || states.contains(t['state'])) && (words.isEmpty || '${t['title']}'.toLowerCase().contains(words))) t
    ];
    final stuck = _list('stuck');
    final errors = ((o?['errors'] as List?) ?? const []).cast<String>();
    final warnings = _list('warnings');
    return ServerShell(
      title: tr('Manage'),
      text: tr('Every film and show, and where it is'),
      trouble: trouble,
      loading: o == null,
      onRefresh: refresh,
      children: [
        if (o != null && o['radarr'] != true && o['sonarr'] != true) Quiet(tr('Neither Radarr nor Sonarr is set up.')),
        if (stuck.isNotEmpty) Heading('${tr('Needs you')} (${stuck.length})'),
        for (final x in stuck) _stuck(x),
        if (errors.isNotEmpty || warnings.isNotEmpty) ...[
          Heading(tr('Warnings')),
          Glass(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              for (final e in errors) Quiet(e),
              for (final w in warnings) Padding(padding: const EdgeInsets.symmetric(vertical: 3), child: Quiet('${w['arr']}: ${w['text']}')),
            ]),
          ),
        ],
        const SizedBox(height: 8),
        TextField(
          decoration: InputDecoration(hintText: tr('Search'), prefixIcon: const Icon(Icons.search_rounded)),
          onChanged: (v) => setState(() {
            _search = v;
            _most = 60;
          }),
        ),
        const SizedBox(height: 10),
        Choices<String>(
          options: {
            for (final g in _groups.entries)
              g.key: '${switch (g.key) { 'all' => tr('All'), 'moving' => tr('On the way'), _ => _state(g.key) }} ${titles.where((t) => g.value == null || g.value!.contains(t['state'])).length}',
          },
          value: _show,
          onPick: (v) => setState(() {
            _show = v;
            _most = 60;
          }),
        ),
        if (o != null && shown.isEmpty) Quiet(tr('Nothing here.')),
        for (final t in shown.take(_most))
          Glass(
            onTap: () => _open(t),
            padding: const EdgeInsets.fromLTRB(16, 12, 16, 12),
            child: Row(children: [
              Expanded(
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Text('${t['title']}${t['year'] == null ? '' : ' (${t['year']})'}', style: const TextStyle(fontWeight: FontWeight.w600)),
                  const SizedBox(height: 3),
                  Quiet(_line(t)),
                ]),
              ),
              Icon(Icons.chevron_right_rounded, color: Pal.quiet),
            ]),
          ),
        if (shown.length > _most) TextButton(onPressed: () => setState(() => _most += 100), child: Text(tr('and {0} more', [shown.length - _most]))),
      ],
    );
  }

  Widget _stuck(Map x) {
    final labels = {'retry': tr('Try again'), 'pick': tr('Pick title'), 'remove': tr('Remove')};
    return Glass(
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Text('${x['title'] ?? x['file']}', style: const TextStyle(fontWeight: FontWeight.w600)),
        if (x['title'] != null) Quiet('${x['file']}'),
        const SizedBox(height: 8),
        Text('${_name(x['arr'] as String)}: ${x['reason']}', style: const TextStyle(color: warm, height: 1.4)),
        const SizedBox(height: 10),
        Wrap(spacing: 8, runSpacing: 8, children: [
          for (final a in (x['can'] as List).cast<String>()) OutlinedButton(onPressed: () => _fix(x, a), child: Text(labels[a] ?? a)),
        ]),
      ]),
    );
  }
}

const _back = Color(0xFF141418);

class _RemoveDialog extends StatefulWidget {
  final String file;
  const _RemoveDialog(this.file);

  @override
  State<_RemoveDialog> createState() => _RemoveDialogState();
}

class _RemoveDialogState extends State<_RemoveDialog> {
  bool _another = false;

  @override
  Widget build(BuildContext context) => AlertDialog(
        backgroundColor: _back,
        title: Text(tr('Remove this download?')),
        content: Column(mainAxisSize: MainAxisSize.min, children: [
          Text(widget.file),
          CheckboxListTile(value: _another, onChanged: (v) => setState(() => _another = v == true), title: Text(tr('Look for another release'))),
        ]),
        actions: [
          TextButton(autofocus: true, onPressed: () => Navigator.pop(context), child: Text(tr('Cancel'))),
          FilledButton(onPressed: () => Navigator.pop(context, _another), child: Text(tr('Remove'))),
        ],
      );
}

/// Quality, follow and a show's seasons.
class _TitleDialog extends StatefulWidget {
  final Map<String, dynamic> d;
  final bool show;
  const _TitleDialog(this.d, {required this.show});

  @override
  State<_TitleDialog> createState() => _TitleDialogState();
}

class _TitleDialogState extends State<_TitleDialog> {
  late int? _quality = widget.d['quality'] as int?;
  late bool _follow = widget.d['monitored'] == true;
  late final List<Map> _seasons = (widget.d['seasons'] as List).cast<Map>();
  late final Set<int> _picked = {for (final s in _seasons) if (s['monitored'] == true) s['number'] as int};

  void _save({bool search = false}) {
    // Seasons only when they were changed, so that Sonarr's own stay.
    final was = {for (final s in _seasons) if (s['monitored'] == true) s['number'] as int};
    Navigator.pop<Map<String, Object?>>(context, {
      'quality': _quality,
      'monitored': _follow,
      'search': search,
      if (widget.show && (was.length != _picked.length || !was.containsAll(_picked))) 'seasons': _picked.toList(),
    });
  }

  @override
  Widget build(BuildContext context) {
    final profiles = (widget.d['profiles'] as List).cast<Map>();
    return AlertDialog(
      backgroundColor: _back,
      title: Text('${widget.d['title']}'),
      content: SizedBox(
        width: 420,
        child: SingleChildScrollView(
          child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
            Quiet(tr('Quality')),
            DropdownButton<int>(
              isExpanded: true,
              value: profiles.any((p) => p['id'] == _quality) ? _quality : null,
              items: [for (final p in profiles) DropdownMenuItem(value: p['id'] as int, child: Text('${p['name']}'))],
              onChanged: (v) => setState(() => _quality = v),
            ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              value: _follow,
              onChanged: (v) => setState(() => _follow = v),
              title: Text(widget.show ? tr('Follow this show') : tr('Follow this film')),
            ),
            if (widget.show)
              for (final s in _seasons)
                CheckboxListTile(
                  contentPadding: EdgeInsets.zero,
                  value: _picked.contains(s['number']),
                  onChanged: (v) => setState(() => v == true ? _picked.add(s['number'] as int) : _picked.remove(s['number'])),
                  title: Text(s['number'] == 0 ? tr('Specials') : tr('Season {0}', [s['number']])),
                  subtitle: Quiet(tr('{0} of {1} episodes', [s['have'], s['episodes']])),
                ),
          ]),
        ),
      ),
      actions: [
        TextButton(autofocus: true, onPressed: () => Navigator.pop(context), child: Text(tr('Cancel'))),
        TextButton(onPressed: () => _save(search: true), child: Text(tr('Search again'))),
        FilledButton(onPressed: _save, child: Text(tr('Save'))),
      ],
    );
  }
}

/// Which film or episode a stuck file is.
class _PickDialog extends StatefulWidget {
  final Map stuck;
  final List<Map> titles;
  const _PickDialog(this.stuck, this.titles);

  @override
  State<_PickDialog> createState() => _PickDialogState();
}

class _PickDialogState extends State<_PickDialog> {
  late final List<Map> _titles = [...widget.titles]..sort((a, b) => '${a['title']}'.toLowerCase().compareTo('${b['title']}'.toLowerCase()));
  int? _title;
  int? _episode;
  List<Map>? _episodes;

  bool get _films => widget.stuck['arr'] == 'radarr';

  @override
  void initState() {
    super.initState();
    final guess = widget.stuck['title_id'] as int?;
    if (guess != null && _titles.any((t) => t['id'] == guess)) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _choose(guess));
    }
  }

  Future<void> _choose(int? id) async {
    if (!mounted) return;
    setState(() {
      _title = id;
      _episode = null;
      _episodes = null;
    });
    if (_films || id == null) return;
    try {
      final d = await callServer(SessionScope.read(context), 'GET', '/api/admin/manage/sonarr/$id', timeout: const Duration(seconds: 30)) as Map;
      if (!mounted || _title != id) return;
      // The file's own S01E02, when it says one.
      final m = RegExp(r's(\d+)[ ._-]?e(\d+)', caseSensitive: false).firstMatch('${widget.stuck['file']}');
      final episodes = (d['episodes'] as List).cast<Map>();
      setState(() {
        _episodes = episodes;
        for (final e in episodes) {
          if (m != null && int.parse(m[1]!) == e['season'] && int.parse(m[2]!) == e['number']) _episode = e['id'] as int;
        }
      });
    } catch (e) {
      if (mounted) tell(context, why(e));
    }
  }

  String _two(Object? n) => '$n'.padLeft(2, '0');

  @override
  Widget build(BuildContext context) {
    final ready = _title != null && (_films || _episode != null);
    return AlertDialog(
      backgroundColor: _back,
      title: Text(tr('Which title is it?')),
      content: SizedBox(
        width: 420,
        child: SingleChildScrollView(
          child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
            Quiet('${widget.stuck['file']}'),
            const SizedBox(height: 12),
            DropdownButton<int>(
              isExpanded: true,
              hint: Text(_films ? tr('Film') : tr('Show')),
              value: _title,
              items: [for (final t in _titles) DropdownMenuItem(value: t['id'] as int, child: Text('${t['title']}${t['year'] == null ? '' : ' (${t['year']})'}', overflow: TextOverflow.ellipsis))],
              onChanged: _choose,
            ),
            if (!_films)
              DropdownButton<int>(
                isExpanded: true,
                hint: Text(tr('Episode')),
                value: _episode,
                items: [for (final e in _episodes ?? const <Map>[]) DropdownMenuItem(value: e['id'] as int, child: Text('S${_two(e['season'])}E${_two(e['number'])} ${e['title']}', overflow: TextOverflow.ellipsis))],
                onChanged: (v) => setState(() => _episode = v),
              ),
            const SizedBox(height: 8),
            Quiet(tr('Not in the list? Ask for it under Requests first.')),
          ]),
        ),
      ),
      actions: [
        TextButton(autofocus: true, onPressed: () => Navigator.pop(context), child: Text(tr('Cancel'))),
        FilledButton(
          onPressed: ready ? () => Navigator.pop<Map<String, Object?>>(context, {'title_id': _title, 'episodes': _films ? <int>[] : [_episode]}) : null,
          child: Text(tr('Import')),
        ),
      ],
    );
  }
}
