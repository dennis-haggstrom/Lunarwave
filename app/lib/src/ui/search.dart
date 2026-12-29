import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../device.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import 'film_page.dart' show CastCard;
import 'livetv.dart' show TvPlayerPage;
import 'backdrop.dart' show Backdrop;
import 'theme.dart';
import 'discover.dart';
import 'widgets.dart';
import '../words.dart';

/// Search everywhere: films, shows, episodes, people and channels, as you
/// type. Recent searches are kept on this device.
class SearchPage extends StatefulWidget {
  final List<Film> films;
  final List<ShowInfo> shows;
  final void Function(Film) onFilm;
  final void Function(ShowInfo) onShow;
  final void Function(EpisodeInfo) onEpisode;
  const SearchPage({
    required this.films,
    required this.shows,
    required this.onFilm,
    required this.onShow,
    required this.onEpisode,
    super.key,
  });

  @override
  State<SearchPage> createState() => _SearchPageState();
}

class _SearchPageState extends State<SearchPage> {
  final _text = TextEditingController();
  Timer? _wait;
  FindView? _found;
  List<ChannelInfo> _allChannels = const [];
  List<ChannelInfo> _channels = const [];
  /// Found on TMDB but not in the library: can be requested from here.
  List<FoundItem> _toRequest = const [];
  List<String> _recent = const [];
  String _shownFor = '';
  bool _busy = false;
  /// A person picked from the results: their films and shows.
  FoundPersonInfo? _person;
  bool _mic = false;

  @override
  void initState() {
    super.initState();
    Device.canListen().then((v) {
      if (mounted && v) setState(() => _mic = true);
    });
    SharedPreferences.getInstance().then((p) {
      if (mounted) setState(() => _recent = p.getStringList('recent_searches') ?? const []);
    });
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final s = SessionScope.of(context);
    if (_allChannels.isEmpty && (s.user?.canLivetv ?? false)) {
      s.channels().then((c) {
        if (mounted) _allChannels = c.channels;
      }, onError: (_) {});
    }
  }

  @override
  void dispose() {
    _wait?.cancel();
    _text.dispose();
    super.dispose();
  }

  void _changed(String q) {
    _wait?.cancel();
    _wait = Timer(const Duration(milliseconds: 250), () => _search(q));
  }

  static String _fold(String s) => s
      .toLowerCase()
      .replaceAll(RegExp('[áàâäãåā]'), 'a')
      .replaceAll(RegExp('[éèêëē]'), 'e')
      .replaceAll(RegExp('[íìîï]'), 'i')
      .replaceAll(RegExp('[óòôöõø]'), 'o')
      .replaceAll(RegExp('[úùûü]'), 'u');

  Future<void> _search(String q) async {
    q = q.trim();
    if (q.isEmpty) {
      setState(() {
        _found = null;
        _channels = const [];
        _toRequest = const [];
        _shownFor = '';
        _person = null;
      });
      return;
    }
    final s = SessionScope.of(context);
    setState(() => _busy = true);
    final words = _fold(q).split(RegExp(r'\s+'));
    final ch = [for (final c in _allChannels) if (words.every(_fold(c.name).contains)) c].take(20).toList();
    // Discover is asked at the same time; its answer fills in when it comes.
    s.search(q).then((r) {
      if (!mounted || _text.text.trim() != q) return;
      setState(() => _toRequest = [for (final x in r) if (x.libraryId == null) x].take(20).toList());
    }, onError: (_) {});
    try {
      final f = await find(baseUrl: s.serverUrl, token: s.token!, query: q);
      if (!mounted || _text.text.trim() != q) return;
      setState(() {
        _found = f;
        _channels = ch;
        _shownFor = q;
        _person = null;
        _busy = false;
      });
    } catch (_) {
      // Away from the server: titles from the saved lists still work.
      if (!mounted || _text.text.trim() != q) return;
      setState(() {
        _found = FindView(
          films: [for (final x in widget.films) if (words.every(_fold(x.title).contains)) x],
          shows: [for (final x in widget.shows) if (words.every(_fold(x.title).contains)) x],
          episodes: const [],
          people: const [],
        );
        _channels = ch;
        _shownFor = q;
        _busy = false;
      });
    }
  }

  /// Something was opened from the results: remember what was searched.
  Future<void> _keep() async {
    final q = _shownFor;
    if (q.isEmpty) return;
    final list = [q, ..._recent.where((r) => r.toLowerCase() != q.toLowerCase())].take(8).toList();
    setState(() => _recent = list);
    (await SharedPreferences.getInstance()).setStringList('recent_searches', list);
  }

  Future<void> _forget() async {
    setState(() => _recent = const []);
    (await SharedPreferences.getInstance()).remove('recent_searches');
  }

  Future<void> _speak() async {
    try {
      final q = await Device.listen(tr('Say a film, show or actor'));
      if (mounted && q != null && q.trim().isNotEmpty) _use(q.trim());
    } catch (_) {
      if (!mounted) return;
      setState(() => _mic = false);
      ScaffoldMessenger.maybeOf(context)?.showSnackBar(SnackBar(content: Text(tr("This device can't listen. Type instead."))));
    }
  }

  void _use(String q) {
    _text.text = q;
    _search(q);
  }

  @override
  Widget build(BuildContext context) {
    final width = MediaQuery.sizeOf(context).width;
    final pad = width > 900 ? 56.0 : 22.0;
    final pw = Device.isTv ? 128.0 : 140.0;
    final f = _found;
    final p = _person;
    final films = p == null ? (f?.films ?? const <Film>[]) : [for (final x in widget.films) if (p.filmIds.contains(x.id)) x];
    final shows = p == null ? (f?.shows ?? const <ShowInfo>[]) : [for (final x in widget.shows) if (p.showIds.contains(x.id)) x];
    final nothing = f != null && films.isEmpty && shows.isEmpty && f.episodes.isEmpty && f.people.isEmpty && _channels.isEmpty && _toRequest.isEmpty;
    final me = SessionScope.of(context).user;

    Widget heading(String t) => Padding(
          padding: EdgeInsets.fromLTRB(pad, 26, pad, 12),
          child: Text(t, style: TextStyle(fontFamily: 'Outfit', fontSize: Device.isTv ? 18 : 20, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
        );
    Widget row(double height, int count, IndexedWidgetBuilder b) =>
        SideRow(height: height, pad: pad, itemCount: count, itemBuilder: b);

    return Scaffold(
      body: Backdrop(
        child: SafeArea(
          child: CustomScrollView(slivers: [
            SliverToBoxAdapter(
              child: Padding(
                padding: EdgeInsets.fromLTRB(pad - 8, 12, pad, 4),
                child: Row(children: [
                  IconButton(tooltip: tr('Back'), onPressed: () => Navigator.of(context).pop(), icon: const Icon(Icons.arrow_back_rounded)),
                  const SizedBox(width: 8),
                  Expanded(
                    child: TvField(
                      controller: _text,
                      autofocus: !Device.isTv,
                      onChanged: _changed,
                      onSubmitted: _search,
                      textInputAction: TextInputAction.search,
                      style: const TextStyle(fontSize: 20),
                      decoration: InputDecoration(
                        hintText: tr('Films, shows, episodes, actors, channels'),
                        prefixIcon: const Icon(Icons.search_rounded),
                        suffixIcon: _busy
                            ? const Padding(padding: EdgeInsets.all(14), child: SizedBox(width: 18, height: 18, child: CircularProgressIndicator(strokeWidth: 2)))
                            : null,
                        filled: true,
                        fillColor: Pal.glass,
                        border: OutlineInputBorder(borderRadius: BorderRadius.circular(40), borderSide: BorderSide.none),
                      ),
                    ),
                  ),
                  if (_mic) ...[
                    const SizedBox(width: 10),
                    IconButton.filledTonal(
                      tooltip: tr('Search by voice'),
                      autofocus: Device.isTv,
                      iconSize: 26,
                      padding: const EdgeInsets.all(13),
                      onPressed: _speak,
                      icon: const Icon(Icons.mic_rounded),
                    ),
                  ],
                ]),
              ),
            ),
            if (f == null && _recent.isNotEmpty) ...[
              SliverToBoxAdapter(
                child: Padding(
                  padding: EdgeInsets.fromLTRB(pad, 24, pad, 8),
                  child: Row(children: [
                    Text(tr('Recent'), style: TextStyle(fontSize: 18, fontWeight: FontWeight.w600)),
                    const Spacer(),
                    TextButton(onPressed: _forget, child: Text(tr('Clear'))),
                  ]),
                ),
              ),
              SliverToBoxAdapter(
                child: Padding(
                  padding: EdgeInsets.symmetric(horizontal: pad),
                  child: Wrap(spacing: 8, runSpacing: 8, children: [
                    for (final r in _recent)
                      ActionChip(
                        avatar: const Icon(Icons.history_rounded, size: 18),
                        label: Text(r),
                        onPressed: () => _use(r),
                      ),
                  ]),
                ),
              ),
            ],
            if (p != null)
              SliverToBoxAdapter(
                child: Padding(
                  padding: EdgeInsets.fromLTRB(pad, 20, pad, 0),
                  child: Row(children: [
                    Text(p.name, style: const TextStyle(fontFamily: 'Outfit', fontSize: 24, fontWeight: FontWeight.w600)),
                    const SizedBox(width: 12),
                    TextButton.icon(
                      onPressed: () => setState(() => _person = null),
                      icon: const Icon(Icons.close_rounded, size: 18),
                      label: Text(tr('All results')),
                    ),
                  ]),
                ),
              ),
            if (nothing)
              SliverToBoxAdapter(
                child: Padding(
                  padding: EdgeInsets.fromLTRB(pad, 40, pad, 0),
                  child: Text(tr('Nothing in your library matches “{0}”. Discover can find it to request.', [_shownFor]),
                      style: const TextStyle(color: Pal.quiet, fontSize: 16)),
                ),
              ),
            if (films.isNotEmpty) ...[
              SliverToBoxAdapter(child: heading(tr('Films'))),
              SliverToBoxAdapter(
                child: row(pw * 1.5 + posterText(context), films.length, (_, i) => PosterCard(
                      film: films[i],
                      width: pw,
                      onTap: () {
                        _keep();
                        widget.onFilm(films[i]);
                      },
                    )),
              ),
            ],
            if (shows.isNotEmpty) ...[
              SliverToBoxAdapter(child: heading(tr('Shows'))),
              SliverToBoxAdapter(
                child: row(pw * 1.5 + posterText(context), shows.length, (_, i) => ShowCard(
                      show: shows[i],
                      width: pw,
                      onTap: () {
                        _keep();
                        widget.onShow(shows[i]);
                      },
                    )),
              ),
            ],
            if (p == null && f != null && f.episodes.isNotEmpty) ...[
              SliverToBoxAdapter(child: heading(tr('Episodes'))),
              SliverToBoxAdapter(
                child: row(300 * 9 / 16 + 12, f.episodes.length, (_, i) => EpisodeCard(
                      episode: f.episodes[i],
                      onTap: () {
                        _keep();
                        widget.onEpisode(f.episodes[i]);
                      },
                    )),
              ),
            ],
            if (p == null && f != null && f.people.isNotEmpty) ...[
              SliverToBoxAdapter(child: heading(tr('People'))),
              SliverToBoxAdapter(
                child: row(170, f.people.length, (_, i) {
                  final x = f.people[i];
                  final n = x.filmIds.length + x.showIds.length;
                  return Lift(
                    radius: 16,
                    grow: 1.03,
                    onTap: () {
                      _keep();
                      setState(() => _person = x);
                    },
                    child: CastCard(person: CastInfo(name: x.name, character: n == 1 ? tr('In 1 title') : tr('In {0} titles', [n]), photoUrl: x.photoUrl)),
                  );
                }),
              ),
            ],
            if (p == null && _channels.isNotEmpty) ...[
              SliverToBoxAdapter(child: heading(tr('Channels'))),
              SliverList.builder(
                itemCount: _channels.length,
                itemBuilder: (context, i) {
                  final c = _channels[i];
                  return Padding(
                    padding: EdgeInsets.fromLTRB(pad, 0, pad, 8),
                    child: Lift(
                      radius: 16,
                      grow: 1.01,
                      onTap: () {
                        _keep();
                        Navigator.of(context).push(MaterialPageRoute(builder: (_) => TvPlayerPage(channels: _channels, index: i)));
                      },
                      child: Container(
                        color: Pal.glass,
                        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
                        child: Row(children: [
                          SizedBox(width: 30, child: Text('${c.number}', style: const TextStyle(color: Pal.quiet))),
                          Expanded(child: Text(c.name, style: const TextStyle(fontWeight: FontWeight.w600))),
                          if (c.now != null)
                            Flexible(child: Text(c.now!.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Pal.quiet))),
                        ]),
                      ),
                    ),
                  );
                },
              ),
            ],
            if (p == null && f != null && _toRequest.isNotEmpty) ...[
              SliverToBoxAdapter(child: heading(tr('Not here yet: request it'))),
              SliverToBoxAdapter(
                child: row(pw * 1.5 + posterText(context), _toRequest.length, (_, i) => FoundCard(
                      item: _toRequest[i],
                      width: pw,
                      onTap: () async {
                        _keep();
                        final x = _toRequest[i];
                        final changed = await showFoundSheet(context, x,
                            canRequest: me == null || me.isAdmin || (x.isShow ? me.canShows : me.canFilms), onOpen: (_, _) {});
                        if (changed == true) _search(_shownFor);
                      },
                    )),
              ),
            ],
            const SliverToBoxAdapter(child: SizedBox(height: 60)),
          ]),
        ),
      ),
    );
  }
}
