import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../plain.dart';
import '../cast.dart';
import '../device.dart';
import 'whats_new.dart';
import 'profiles.dart';
import 'search.dart';
import '../downloads.dart';
import '../problems.dart';
import '../rust/api/palantiri.dart';
import '../mine.dart';
import 'hero_clip.dart';
import '../session.dart';
import '../updates.dart';
import 'account.dart';
import 'discover.dart';
import 'server_page.dart';
import 'downloads_ui.dart';
import 'collection_page.dart';
import 'film_page.dart';
import 'livetv.dart';
import 'player.dart';
import 'show_page.dart';
import 'backdrop.dart';
import 'wave.dart';
import 'theme.dart';
import 'tv.dart';
import 'widgets.dart';
import '../words.dart';

class HomePage extends StatefulWidget {
  const HomePage({super.key});

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  final _scroll = ScrollController();
  // Where each tab was scrolled to, so Home → Films → Home comes back to
  // the same place.
  final _offsets = <int, double>{};
  /// Search on the Films and Shows tabs (by title, ignoring case and accents).
  final _search = TextEditingController();
  String _query = '';

  static String _fold(String s) {
    const from = 'åäàáâãéèêëíìîïóòôõöúùûüýñçø';
    const to = 'aaaaaaeeeeiiiiooooouuuuyncø';
    final b = StringBuffer();
    for (final ch in s.toLowerCase().split('')) {
      final i = from.indexOf(ch);
      b.write(i < 0 ? ch : to[i]);
    }
    return b.toString();
  }

  bool _matches(String title) => _query.isEmpty || _fold(title).contains(_fold(_query.trim()));

  Widget _searchField({double? width}) => SizedBox(
        width: width,
        child: TvField(
          controller: _search,
          textInputAction: TextInputAction.search,
          // A pill, like the A–Z / New / Year buttons beside it.
          decoration: InputDecoration(
            hintText: tr('Search'),
            isDense: true,
            filled: true,
            fillColor: Pal.glass,
            constraints: const BoxConstraints(minHeight: 40, maxHeight: 40),
            contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
            border: OutlineInputBorder(borderRadius: BorderRadius.circular(40), borderSide: BorderSide.none),
            enabledBorder: OutlineInputBorder(borderRadius: BorderRadius.circular(40), borderSide: BorderSide.none),
            focusedBorder: OutlineInputBorder(borderRadius: BorderRadius.circular(40), borderSide: const BorderSide(color: Colors.white, width: 2)),
            prefixIcon: const Icon(Icons.search_rounded, color: Pal.quiet, size: 20),
            suffixIcon: _query.isEmpty || Device.isTv
                ? null
                : IconButton(
                    tooltip: tr('Clear'),
                    icon: const Icon(Icons.close_rounded, color: Pal.quiet),
                    onPressed: () => setState(() {
                      _search.clear();
                      _query = '';
                    }),
                  ),
          ),
          onChanged: (v) => setState(() => _query = v),
        ),
      );

  /// The Films/Shows heading line: search beside A–Z / New / Year; on a
  /// phone the search gets its own line below.
  List<Widget> _headingWithSearch(String title, int count, double pad, Widget sort) {
    final narrow = MediaQuery.sizeOf(context).width < 600;
    final tools = narrow
        ? sort
        : Row(mainAxisSize: MainAxisSize.min, children: [_searchField(width: 240), const SizedBox(width: 12), sort]);
    return [
      SliverToBoxAdapter(child: _heading(title, count, pad, tools)),
      if (narrow) SliverToBoxAdapter(child: Padding(padding: EdgeInsets.fromLTRB(pad, 0, pad, 16), child: _searchField())),
    ];
  }
  HomeView? _home;
  List<Film>? _all;
  List<ShowInfo>? _shows;
  String _sort = 'title';
  String _showSort = 'title';
  int _section = 0; // 0 home, 1 films, 2 shows, 3 live TV, 4 discover

  /// Sections this person has no access to (the Keeper decides).
  Set<int> _hiddenSections(Session s) {
    final u = s.user;
    if (u == null) return const {};
    return {
      if (!u.canFilms) 1,
      if (!u.canShows) 2,
      if (!u.canLivetv) 3,
      if (!u.canFilms && !u.canShows) 4,
      if (!u.isAdmin || s.looking || Device.isTv) _serverTab,
    };
  }

  int _shownSection(Session s) => _hiddenSections(s).contains(_section) ? 0 : _section;
  List<RequestInfo> _arrived = const [];
  String? _error;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_home == null && _error == null) _load();
    Mine.instance.load(SessionScope.of(context));
  }

  @override
  void initState() {
    super.initState();
    Mine.instance.addListener(_mineChanged);
    language.addListener(_languageChanged);
  }

  /// The server's own words (the shelves, notifications) in it too.
  void _languageChanged() {
    if (mounted) unawaited(_load());
  }

  void _mineChanged() {
    if (mounted) setState(() {});
  }

  /// Showing the saved copy because the server can't be reached.
  bool _offline = false;
  Timer? _retry;

  void _fill(HomeView home, List<Film> all, List<ShowInfo> shows) {
    _home = home;
    _all = all;
    _shows = shows;
    homeReady.value = true;
    // Continue watching plays straight from here: have a player ready.
    if (!Device.isTv) WarmPlayer.warm();
    screensaverArt
      ..clear()
      ..addAll([
        for (final f in all)
          if (f.backdropUrl != null) (f.backdropUrl!, f.title),
        for (final s in shows)
          if (s.backdropUrl != null) (s.backdropUrl!, s.title),
      ]);
  }

  /// Back from a film or the player: only what can have changed (Home,
  /// and the list on screen). Everything stays where it was meanwhile.
  Future<void> _refresh() async {
    if (_home == null) return _load();
    final s = SessionScope.of(context);
    final sec = _shownSection(s);
    try {
      final h = await s.home();
      final all = sec == 1 ? await s.films(_sort) : _all!;
      final shows = sec == 2 ? await s.shows(_showSort) : _shows!;
      if (mounted) {
        setState(() {
          _fill(h, all, shows);
          _offline = false;
        });
      }
    } catch (_) {}
  }

  /// A list tab opened: freshen it quietly (watched marks may be old).
  Future<void> _refreshList(int section) async {
    final s = SessionScope.of(context);
    try {
      if (section == 1) {
        final all = await s.films(_sort);
        if (mounted) setState(() => _all = all);
      } else if (section == 2) {
        final shows = await s.shows(_showSort);
        if (mounted) setState(() => _shows = shows);
      }
    } catch (_) {}
  }

  Future<void> _load() async {
    final s = SessionScope.of(context);
    _retry?.cancel();
    // Open at once on what Home looked like last time; the fresh copy
    // slides in when the server answers.
    if (_home == null) {
      try {
        final saved = await Future.wait([s.savedHome(), s.savedFilms(_sort), s.savedShows(_showSort)]);
        if (mounted && _home == null && saved.every((v) => v != null)) {
          setState(() => _fill(saved[0] as HomeView, saved[1] as List<Film>, saved[2] as List<ShowInfo>));
        }
      } catch (_) {}
    }
    try {
      final results = await Future.wait([s.home(), s.films(_sort), s.shows(_showSort)]);
      if (!mounted) return;
      setState(() {
        _fill(results[0] as HomeView, results[1] as List<Film>, results[2] as List<ShowInfo>);
        _error = null;
        _offline = false;
      });
    } catch (e) {
      if (!mounted) return;
      // This sign-in waits for its PIN (the app was closed at "Who's
      // watching?"): ask again.
      if (e.toString().contains('enter your PIN')) {
        _askedWho = true;
        await WhoIsWatching.open(context, start: true);
        if (mounted) unawaited(_load());
        return;
      }
      setState(() {
        if (_home != null) {
          _offline = true;
        } else {
          _error = plain(e);
        }
      });
      homeReady.value = true;
      // Try again quietly now and then; home Wi-Fi may come back.
      _retry = Timer(const Duration(seconds: 30), () {
        if (mounted) _load();
      });
    }
    unawaited(Downloads.instance.load(s));
    if (_offline) return;
    try {
      final arrived = await s.arrived();
      if (mounted) setState(() => _arrived = arrived);
      unawaited(Device.toldRequests([for (final r in arrived) r.id]));
    } catch (_) {}
    if (s.token != null) unawaited(Problems.start(s));
    if (_error == null && s.token != null && !s.looking) unawaited(Device.watchRequests(serverBase(baseUrl: s.serverUrl), s.token!));
    // A newer app on the server: offer it once per start.
    if (mounted && _error == null) {
      // "Who's watching?" once per start, when it's switched on. (Also when
      // only one person has a sign-in here: a Keeper's can become anyone.)
      if (!_askedWho && s.askWho) {
        _askedWho = true;
        await WhoIsWatching.open(context, start: true);
        // Everything it asked for meanwhile was refused.
        if (mounted) unawaited(_load());
        return;
      }
      _askedWho = true;
      if (!mounted || s.looking) return;
      await showWhatsNewOnce(context);
      if (mounted) unawaited(offerUpdateOnce(context, s));
    }
  }

  static bool _askedWho = false;

  Future<void> _openLibrary(bool isShow, int id) async {
    final s = SessionScope.of(context);
    try {
      if (isShow) {
        final page = await s.show(id);
        if (mounted) await _openShow(page.show_);
      } else {
        final f = await s.film(id);
        if (mounted) await _open(f);
      }
    } catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(plain(e))));
    }
  }

  Future<void> _dismissArrived(RequestInfo r, {bool open = false}) async {
    setState(() => _arrived = _arrived.where((a) => a.id != r.id).toList());
    SessionScope.of(context).markRequestSeen(r.id).catchError((_) {});
    if (open && r.libraryId != null) await _openLibrary(r.isShow, r.libraryId!);
  }

  Future<void> _open(Film f, {String? hero}) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => FilmPage(film: f, hero: hero)));
    _refresh();
  }

  Future<void> _openSearch() async {
    await Navigator.of(context).push(MaterialPageRoute(
      builder: (_) => SearchPage(
        films: _all ?? const [],
        shows: _shows ?? const [],
        onFilm: (f) => _open(f),
        onShow: (x) => _openShow(x),
        onEpisode: (e) => _playEpisode(e),
      ),
    ));
  }

  /// Off Continue watching: watched, or just forgotten (back to the start).
  Future<void> _finish(Film f, bool watched) async {
    setState(() => _home = _without(_home!, f.id));
    // Either way the position goes back to 0, so it leaves the row.
    await orSay(context, () => SessionScope.of(context).setWatched(f.id, watched));
    if (mounted) _refresh();
  }

  static HomeView _without(HomeView h, int id) => HomeView(
        nextUp: h.nextUp,
        newShows: h.newShows,
        showCount: h.showCount,
        spotlight: h.spotlight,
        continueWatching: [for (final x in h.continueWatching) if (x.id != id) x],
        recentlyAdded: h.recentlyAdded,
        shelves: h.shelves,
        filmCount: h.filmCount,
        collections: h.collections,
      );

  Future<void> _openCollection(CollectionInfo c) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => CollectionPage(id: c.id, name: c.name)));
    _refresh();
  }

  Future<void> _play(Film f) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => PlayerPage(item: Playable.film(f), resume: true)));
    _refresh();
  }

  Future<void> _openShow(ShowInfo show) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => ShowPage(show: show)));
    _refresh();
  }

  Future<void> _playEpisode(EpisodeInfo e) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => PlayerPage(item: Playable.episode(e), resume: true)));
    _refresh();
  }

  Widget _sortButtons(String value, ValueChanged<String> onChanged) => SegmentedButton<String>(
        showSelectedIcon: false,
        style: withFocusRing(SegmentedButton.styleFrom(
          backgroundColor: Pal.glass,
          selectedBackgroundColor: Colors.white,
          selectedForegroundColor: Colors.black,
          side: BorderSide.none,
        )),
        segments: [
          ButtonSegment(value: 'title', label: Text('A–Z')),
          ButtonSegment(value: 'added', label: Text(tr('New'))),
          ButtonSegment(value: 'year', label: Text(tr('Year'))),
        ],
        selected: {value},
        onSelectionChanged: (v) => onChanged(v.first),
      );

  Widget _heading(String title, int? count, double pad, Widget? trailing) => Padding(
        padding: EdgeInsets.fromLTRB(pad, 22, pad, 20),
        child: Row(children: [
          Text(title, style: TextStyle(fontFamily: 'Outfit', fontSize: pageTitleSize(context), fontWeight: FontWeight.w600, letterSpacing: -0.3)),
          const SizedBox(width: 12),
          if (count != null) Text('$count', style: const TextStyle(color: Pal.quiet, fontSize: 16)),
          const Spacer(),
          ?trailing,
        ]),
      );

  Widget _grid(int count, double pad, Widget Function(int) item) => SliverPadding(
        padding: EdgeInsets.fromLTRB(pad, 0, pad, 48),
        sliver: SliverGrid(
          gridDelegate: SliverGridDelegateWithMaxCrossAxisExtent(
            // Bigger posters on a big window, phone size on a phone.
            maxCrossAxisExtent: _posterW(context) + 20,
            mainAxisSpacing: 26,
            crossAxisSpacing: 22,
            // No title under the poster on a TV.
            childAspectRatio: Device.isTv ? 150 / (225 + 4) : 150 / (225 + 50),
          ),
          delegate: SliverChildBuilderDelegate((context, i) => Reveal(index: i % 12, child: item(i)), childCount: count),
        ),
      );

  /// An empty page says why, and offers the way on: Discover, where
  /// anything missing can be requested.
  /// Poster width: grows with a wide window (a 1440p monitor shows
  /// posters near 200 wide instead of phone-sized ones).
  static double _posterW(BuildContext context) {
    if (Device.isTv) return 128;
    final w = MediaQuery.sizeOf(context).width;
    return w < 1400 ? 150 : (w / 11).clamp(150.0, 210.0);
  }

  Widget _empty(String text, double pad, {String? action}) => SliverToBoxAdapter(
        child: Padding(
          padding: EdgeInsets.symmetric(horizontal: pad, vertical: 40),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(text, style: const TextStyle(color: Pal.quiet, fontSize: 15)),
            if (action != null && !_hiddenSections(SessionScope.of(context)).contains(4)) ...[
              const SizedBox(height: 16),
              FilledButton.icon(
                onPressed: () => _selectSection(4),
                icon: const Icon(Icons.explore_rounded),
                label: Text(action),
              ),
            ],
          ]),
        ),
      );

  /// My list as films and shows, newest saved first.
  List<Object> _myList() {
    final films = {for (final f in _all ?? const <Film>[]) f.id: f};
    final shows = {for (final x in _shows ?? const <ShowInfo>[]) x.id: x};
    return [
      for (final (k, id) in Mine.instance.list)
        if (k == 'movie' && films[id] != null) films[id]! else if (k == 'show' && shows[id] != null) shows[id]!,
    ];
  }

  List<Widget> _homeSlivers(HomeView home, List<Film> spotlight, double pad) {
    final session = SessionScope.of(context);
    final resumeW = Device.isTv || MediaQuery.sizeOf(context).width < 900 ? 300.0 : 380.0;
    // On a TV the posters are a little smaller, so a whole row with its
    // heading fits below the details (a 1080p TV is 960x540 for the app).
    final pw = _posterW(context);
    final posterRow = pw * 1.5 + (Device.isTv ? 4 : 56);
    return [
      for (final r in _arrived)
        SliverToBoxAdapter(
          child: _ArrivedBanner(
            request: r,
            pad: pad,
            onOpen: () => _dismissArrived(r, open: true),
            onDismiss: () => _dismissArrived(r),
          ),
        ),
      // On a TV the details of the focused poster sit above the rows, so the
      // greeting and the big card make way for them.
      if (!Device.isTv && spotlight.isEmpty) SliverToBoxAdapter(child: _Greeting(name: session.user?.name ?? '', home: home, pad: pad)),
      if (spotlight.isNotEmpty && !Device.isTv)
        SliverToBoxAdapter(
          child: _Spotlight(
            films: spotlight,
            pad: pad,
            onPlay: _play,
            onMore: _open,
            // Phones: the top bar lies on the picture and scrolls away with it.
            top: MediaQuery.sizeOf(context).width < 600
                ? _TopBar(name: session.user?.name ?? '', onSignOut: session.signOut, pad: pad, account: true, onSearch: _openSearch)
                : null,
          ),
        ),
      if (home.continueWatching.isNotEmpty)
        _Row(
          title: tr('Continue watching'),
          pad: pad,
          height: resumeW * 9 / 16 + 12,
          children: [
            for (final (i, f) in home.continueWatching.indexed)
              Reveal(
                index: i,
                child: HoldMenu(
                  title: f.title,
                  onTap: () => _play(f),
                  actions: [
                    (Icons.play_arrow_rounded, tr('Resume'), () => _play(f)),
                    (Icons.info_outline_rounded, tr('About the film'), () => _open(f)),
                    (Icons.check_circle_outline_rounded, tr('Mark watched'), () => _finish(f, true)),
                    (Icons.remove_circle_outline_rounded, tr('Remove from Continue watching'), () => _finish(f, f.watched)),
                  ],
                  child: ResumeCard(
                    film: f,
                    width: resumeW,
                    onTap: () => _play(f),
                    onRest: () => WarmPlayer.load(SessionScope.read(context), Playable.film(f)),
                  ),
                ),
              ),
          ],
        ),
      if (_myList().isNotEmpty)
        _Row(
          title: tr('My list'),
          pad: pad,
          height: posterRow,
          children: [
            for (final (i, x) in _myList().indexed)
              Reveal(
                index: i,
                child: switch (x) {
                  Film f => PosterCard(film: f, width: pw, hero: 'my${f.id}', onTap: () => _open(f, hero: 'my${f.id}')),
                  ShowInfo sh => ShowCard(show: sh, width: pw, onTap: () => _openShow(sh)),
                  _ => const SizedBox.shrink(),
                },
              ),
          ],
        ),
      if (Downloads.supported) SliverToBoxAdapter(child: DownloadsRow(pad: pad)),
      if (home.nextUp.isNotEmpty)
        _Row(
          title: tr('Next up'),
          pad: pad,
          height: 300 * 9 / 16 + 12,
          children: [
            for (final (i, e) in home.nextUp.indexed) Reveal(index: i, child: EpisodeCard(episode: e, onTap: () => _playEpisode(e), onRest: () => WarmPlayer.load(SessionScope.read(context), Playable.episode(e)))),
          ],
        ),
      if (home.recentlyAdded.isNotEmpty)
        _Row(
          title: tr('Recently added films'),
          pad: pad,
          height: posterRow,
          children: [
            for (final (i, f) in home.recentlyAdded.indexed) Reveal(index: i, child: PosterCard(film: f, width: pw, hero: 'new${f.id}', onTap: () => _open(f, hero: 'new${f.id}'))),
          ],
        ),
      if (home.newShows.isNotEmpty)
        _Row(
          title: tr('New shows'),
          pad: pad,
          height: posterRow,
          children: [
            for (final (i, s) in home.newShows.indexed) Reveal(index: i, child: ShowCard(show: s, width: pw, onTap: () => _openShow(s))),
          ],
        ),
      if (home.collections.isNotEmpty)
        _Row(
          title: tr('Collections'),
          pad: pad,
          height: posterRow,
          children: [
            for (final (i, c) in home.collections.indexed)
              Reveal(index: i, child: CollectionCard(collection: c, width: pw, onTap: () => _openCollection(c))),
          ],
        ),
      for (final shelf in home.shelves)
        _Row(
          title: shelf.title,
          pad: pad,
          height: posterRow,
          children: [
            for (final (i, f) in shelf.films.indexed) Reveal(index: i, child: PosterCard(film: f, width: pw, hero: '${shelf.id}${f.id}', onTap: () => _open(f, hero: '${shelf.id}${f.id}'))),
          ],
        ),
      const SliverToBoxAdapter(child: SizedBox(height: 48)),
    ];
  }

  List<Widget> _filmSlivers(double pad) {
    final every = _all ?? const <Film>[];
    final all = every.where((f) => _matches(f.title)).toList();
    return [
      ..._headingWithSearch(tr('Films'), all.length, pad, _sortButtons(_sort, (v) {
          setState(() => _sort = v);
          _load();
        })),
      if (every.isEmpty)
        _empty(tr('No films yet. The server scans your Movies folder on start and every hour.'), pad, action: tr('Request a film'))
      else if (all.isEmpty)
        _empty(tr('No film matches “{0}”. It may be one to request.', [_query.trim()]), pad, action: tr('Look in Discover'))
      else
        _grid(all.length, pad, (i) => PosterCard(film: all[i], width: double.infinity, hero: 'all${all[i].id}', onTap: () => _open(all[i], hero: 'all${all[i].id}'))),
    ];
  }

  List<Widget> _showSlivers(double pad) {
    final every = _shows ?? const <ShowInfo>[];
    final all = every.where((s) => _matches(s.title)).toList();
    return [
      ..._headingWithSearch(tr('Shows'), all.length, pad, _sortButtons(_showSort, (v) {
          setState(() => _showSort = v);
          _load();
        })),
      if (every.isEmpty)
        _empty(tr('No shows yet. The server scans your TV folder on start and every hour.'), pad, action: tr('Request a show'))
      else if (all.isEmpty)
        _empty(tr('No show matches “{0}”. It may be one to request.', [_query.trim()]), pad, action: tr('Look in Discover'))
      else
        _grid(all.length, pad, (i) => ShowCard(show: all[i], width: double.infinity, onTap: () => _openShow(all[i]))),
    ];
  }

  @override
  void dispose() {
    Mine.instance.removeListener(_mineChanged);
    language.removeListener(_languageChanged);
    _retry?.cancel();
    _scroll.dispose();
    _search.dispose();
    super.dispose();
  }

  void _selectSection(int i) {
    if (i == _serverTab) {
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => const ServerPage()));
      return;
    }
    setTvFocus(null);
    if (i == _section && _scroll.hasClients) {
      _scroll.animateTo(0, duration: const Duration(milliseconds: 400), curve: Curves.easeOutCubic);
      return;
    }
    if (_scroll.hasClients) _offsets[_section] = _scroll.offset;
    setState(() {
      _section = i;
      _search.clear();
      _query = '';
    });
    _refreshList(i);
    // TV keeps starting at the top: the remote's place begins there.
    final back = Device.isTv ? null : _offsets[i];
    if (back != null && back > 0) {
      void restore([int tries = 0]) {
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (!mounted || !_scroll.hasClients || _section != i) return;
          final max = _scroll.position.maxScrollExtent;
          // The page may still be building its rows: try a few frames.
          if (max < back && tries < 10) return restore(tries + 1);
          _scroll.jumpTo(back.clamp(0.0, max));
        });
      }
      restore();
    }
  }

  @override
  Widget build(BuildContext context) {
    final session = SessionScope.of(context);
    final home = _home;
    final spotlight = home == null
        ? const <Film>[]
        : (home.spotlight.isNotEmpty
            ? home.spotlight
            : [...home.continueWatching.take(1), ...home.recentlyAdded.where((f) => !f.watched).take(4)]);
    final width = MediaQuery.sizeOf(context).width;
    final tv = Device.isTv;
    final ready = home != null && _error == null;
    final wide = width >= 600;
    // Wide windows: the menu floats over the top of the page; the big
    // picture runs underneath it and other pages start below it.
    final floats = !tv && ready && wide;
    final pad = width > 900 ? 56.0 : 22.0;

    final topBar = _TopBar(
        name: session.user?.name ?? '', onSignOut: session.signOut, pad: pad, account: home == null || _error != null || width < 600,
        onSearch: home != null && _error == null && width < 600 ? _openSearch : null);
    final sections = home == null || _error != null
        ? null
        : _Sections(
            pad: tv ? 12 : pad,
            selected: _shownSection(session),
            hidden: _hiddenSections(session),
            onSelect: _selectSection,
          );
    final shownNow = _shownSection(session);
    // Phones: on Home the bar floats over the big picture; elsewhere it
    // scrolls with the page. Wide windows have the floating menu instead.
    final floatBar = !tv && ready && !wide && shownNow == 0 && spotlight.isNotEmpty;
    final list = CustomScrollView(
      controller: _scroll,
      // Computers and phones: posters a screen or two ahead start loading early.
      scrollCacheExtent: Device.isTv ? null : const ScrollCacheExtent.viewport(1.5),
      slivers: [
        if (!tv && !floats && !floatBar) SliverToBoxAdapter(child: topBar),
        if (floats && !(shownNow == 0 && spotlight.isNotEmpty)) SliverToBoxAdapter(child: SizedBox(height: _TopPill.height + MediaQuery.paddingOf(context).top)),
        if (_error != null)
          SliverFillRemaining(
            hasScrollBody: false,
            child: Center(
              child: Column(mainAxisSize: MainAxisSize.min, children: [
                Text(_error!, style: const TextStyle(color: Pal.quiet, fontSize: 16)),
                const SizedBox(height: 16),
                OutlinedButton(onPressed: _load, child: Text(tr('Try again'))),
                // Away from home: what's on the phone still plays.
                DownloadsRow(pad: pad),
              ]),
            ),
          )
        else if (home == null)
          // The shape of the page at once, filled in when the server answers.
          SliverToBoxAdapter(child: _Skeleton(pad: pad, hero: !tv && _section == 0))
        else ...[
          // The account button sits on the same line as the tabs (phones:
          // the tabs need the whole width, so it stays in the top corner).
          if (_offline) SliverToBoxAdapter(child: _OfflineNote(pad: tv ? 12 : pad, onRetry: _load)),
          ...switch (_shownSection(session)) {
            1 => _filmSlivers(pad),
            2 => _showSlivers(pad),
            3 => [LiveTvSection(pad: pad)],
            4 => [DiscoverSection(pad: pad, onOpen: _openLibrary)],
            _ => _homeSlivers(home, spotlight, pad),
          },
          if (tv) const SliverToBoxAdapter(child: SizedBox(height: 240)),
          // Phones: the last row clears the menu that floats at the bottom.
          if (!tv && !wide) SliverToBoxAdapter(child: SizedBox(height: 70 + MediaQuery.paddingOf(context).bottom)),
        ],
      ],
    );

    // TV: what the rows start on before the remote has touched anything.
    final shown = _shownSection(session);
    final Object? first = home == null || _error != null
        ? null
        : switch (shown) {
            0 => spotlight.firstOrNull ?? home.recentlyAdded.firstOrNull,
            1 => _all?.firstOrNull,
            2 => _shows?.firstOrNull,
            _ => null,
          };
    final hero = tv && first != null;
    final screenH = MediaQuery.sizeOf(context).height;

    // Back on another tab goes to Home first; only Home lets the app close.
    return PopScope(
      canPop: shown == 0,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop && shown != 0) {
          setTvFocus(null);
          setState(() => _section = 0);
        }
      },
      child: Scaffold(
      extendBody: true,
      body: Backdrop(
        child: tv
            // TV: like Jellyfin, the top bar and the tabs stay put and only
            // the rows below them move. Above the rows: the backdrop and
            // details of whatever the remote is on.
            ? Stack(fit: StackFit.expand, children: [
                if (hero) TvBackdrop(fallback: first),
                Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                  // One bar: the logo, the tabs and the account button.
                  SafeArea(
                    bottom: false,
                    child: Padding(
                      padding: EdgeInsets.fromLTRB(pad, 12, pad, 4),
                      child: Row(children: [
                        const WaveLogo(size: 38),
                        const SizedBox(width: 10),
                        Expanded(child: sections ?? const SizedBox(height: 56)),
                        _SearchButton(onTap: _openSearch),
                        const SizedBox(width: 10),
                        _AccountButton(name: session.user?.name ?? ''),
                      ]),
                    ),
                  ),
                  if (hero) TvDetails(height: (screenH * 0.3).clamp(130.0, 280.0), pad: pad, fallback: first),
                  Expanded(
                    child: Device.lite
                        ? list
                        : ShaderMask(
                            // A short fade (24 px) under the bar.
                            shaderCallback: (r) => LinearGradient(
                              begin: Alignment.topCenter,
                              end: Alignment.bottomCenter,
                              colors: const [Colors.transparent, Colors.black],
                              stops: [0, (24 / r.height).clamp(0.0, 1.0)],
                            ).createShader(r),
                            blendMode: BlendMode.dstIn,
                            child: list,
                          ),
                  ),
                ]),
              ])
            : Stack(fit: StackFit.expand, children: [
                Positioned.fill(
                  child: Stack(fit: StackFit.expand, children: [
                    RefreshIndicator(
                      onRefresh: _load,
                      color: Colors.black,
                      backgroundColor: Colors.white,
                      child: list,
                    ),
                  ]),
                ),
                if (floats)
                  Positioned(left: 0, top: 0, right: 0, child: _TopPill(
                    pad: pad,
                    scroll: _scroll,
                    selected: shownNow,
                    hidden: _hiddenSections(session),
                    name: session.user?.name ?? '',
                    onSearch: _openSearch,
                    onSelect: _selectSection,
                  )),
              ]),
      ),
      bottomNavigationBar: !tv && ready && !wide
          ? _BottomBar(selected: shownNow, hidden: _hiddenSections(session), onSelect: _selectSection)
          : null,
      ),
    );
  }
}

class _TopBar extends StatelessWidget {
  final String name;
  final VoidCallback onSignOut;
  final double pad;
  /// Only while the tabs aren't there yet (loading, error); otherwise the
  /// account button is on the tabs line.
  final bool account;
  /// Phones: search sits beside the account button up here.
  final VoidCallback? onSearch;
  const _TopBar({required this.name, required this.onSignOut, required this.pad, this.account = false, this.onSearch});

  @override
  Widget build(BuildContext context) => SafeArea(
        bottom: false,
        child: Padding(
          padding: EdgeInsets.fromLTRB(pad, 14, pad, 6),
          child: Row(children: [
            const WaveLogo(size: 32),
            const SizedBox(width: 12),
            const Wordmark(size: 25),
            const Spacer(),
            // Wide windows have it on the tabs line instead.
            if (account) const CastButton(),
            if (onSearch != null) ...[_SearchButton(onTap: onSearch!), const SizedBox(width: 10)],
            if (account) _AccountButton(name: name) else const SizedBox(height: 40),
          ]),
        ),
      );
}

class _SearchButton extends StatelessWidget {
  final VoidCallback onTap;
  const _SearchButton({required this.onTap});

  @override
  Widget build(BuildContext context) => Tooltip(
        message: tr('Search'),
        child: Material(
          color: Pal.float,
          shape: const CircleBorder(),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: onTap,
            focusColor: const Color(0x55FFFFFF),
            child: const SizedBox(width: 44, height: 44, child: Icon(Icons.search_rounded, size: 22, color: Colors.white)),
          ),
        ),
      );
}

class _AccountButton extends StatelessWidget {
  final String name;
  const _AccountButton({required this.name});

  @override
  Widget build(BuildContext context) => Tooltip(
        message: tr('Your account'),
        child: Material(
          color: Pal.float,
          shape: const CircleBorder(),
          clipBehavior: Clip.antiAlias,
          child: Ink(
            decoration: const BoxDecoration(gradient: LinearGradient(begin: Alignment.topLeft, end: Alignment.bottomRight, colors: Pal.waveColors)),
            child: InkWell(
            onTap: () => AccountPage.open(context),
            focusColor: const Color(0x99FFFFFF),
            child: SizedBox(
              width: 44,
              height: 44,
              child: Center(
                child: Text(name.isEmpty ? '?' : name[0].toUpperCase(),
                    style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 16, color: Pal.black)),
              ),
            ),
          ),
          ),
        ),
      );
}

class _Greeting extends StatelessWidget {
  final String name;
  final HomeView home;
  final double pad;
  const _Greeting({required this.name, required this.home, required this.pad});

  @override
  Widget build(BuildContext context) {
    final h = DateTime.now().hour;
    final part = h < 5 ? tr('Good night') : h < 12 ? tr('Good morning') : h < 18 ? tr('Good afternoon') : tr('Good evening');
    final toFinish = home.continueWatching.length;
    final line = [
      home.showCount > 0
          ? tr('{0} {1} and {2} {3} on your server', [home.filmCount, tr(home.filmCount == 1 ? 'film' : 'films'), home.showCount, tr(home.showCount == 1 ? 'show' : 'shows')])
          : tr('{0} {1} on your server', [home.filmCount, tr(home.filmCount == 1 ? 'film' : 'films')]),
      if (toFinish > 0) tr('{0} to finish', [toFinish]),
      if (home.nextUp.isNotEmpty) tr('{0} {1} up next', [home.nextUp.length, tr(home.nextUp.length == 1 ? 'episode' : 'episodes')]),
      if (home.recentlyAdded.isNotEmpty) tr('newest: {0}', [home.recentlyAdded.first.title]),
    ].join('  ·  ');
    return Padding(
      padding: EdgeInsets.fromLTRB(pad, 18, pad, 18),
      child: Reveal(
        index: 0,
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text('$part, $name', style: const TextStyle(fontFamily: 'Outfit', fontSize: 30, fontWeight: FontWeight.w600, letterSpacing: -0.8)),
          const SizedBox(height: 6),
          Text(line, style: const TextStyle(color: Pal.quiet, fontSize: 15)),
        ]),
      ),
    );
  }
}

/// The big banner: slowly drifts through unwatched films, one every
/// 8 seconds, with a soft zoom. Arrows, dots and the remote move it too.
class _Spotlight extends StatefulWidget {
  final List<Film> films;
  final double pad;
  final void Function(Film) onPlay;
  final void Function(Film) onMore;
  final Widget? top;
  const _Spotlight({required this.films, required this.pad, required this.onPlay, required this.onMore, this.top});

  @override
  State<_Spotlight> createState() => _SpotlightState();
}

class _SpotlightState extends State<_Spotlight> {
  int _i = 0;
  Timer? _timer;
  bool _paused = false;

  /// A clip of the film is playing: the picture stays until it's over.
  bool _moving = false;

  @override
  void initState() {
    super.initState();
    _restart();
  }

  void _restart() {
    _timer?.cancel();
    if (widget.films.length > 1) {
      _timer = Timer.periodic(const Duration(seconds: 8), (_) {
        if (!_paused && !_moving && mounted) setState(() => _i = (_i + 1) % widget.films.length);
      });
    }
  }

  void _go(int i) {
    setState(() {
      _i = i % widget.films.length;
      _moving = false;
    });
    _restart();
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final film = widget.films[_i % widget.films.length];
    final size = MediaQuery.sizeOf(context);
    final phone = size.width < 700;
    final h = phone ? (size.height * 0.68).clamp(420.0, 640.0) : (size.height * 0.8).clamp(460.0, 860.0);
    final left = phone ? 22.0 : widget.pad + 8;
    final resume = film.positionSecs > 0;
    return MouseRegion(
      onEnter: (_) => _paused = true,
      onExit: (_) => _paused = false,
      child: Padding(
        padding: EdgeInsets.zero,
        child: ClipRRect(
          borderRadius: BorderRadius.zero,
          child: SizedBox(
            height: h,
            child: Stack(fit: StackFit.expand, children: [
              AnimatedSwitcher(
                duration: const Duration(milliseconds: 1100),
                switchInCurve: Curves.easeOut,
                switchOutCurve: Curves.easeIn,
                layoutBuilder: (current, previous) =>
                    Stack(fit: StackFit.expand, children: [...previous, ?current]),
                child: KeyedSubtree(
                  key: ValueKey(film.id),
                  child: film.backdropUrl != null
                      ? TweenAnimationBuilder<double>(
                          tween: Tween(begin: 1.0, end: 1.07),
                          duration: const Duration(seconds: 9),
                          builder: (context, z, c) => Transform.scale(scale: z, child: c),
                          child: Poster(film, wide: true, label: false, imageWidth: screenImageWidth(context)),
                        )
                      : Stack(fit: StackFit.expand, children: [
                          const ColoredBox(color: Color(0xFF0E1018)),
                          Positioned(right: h * 0.12, top: h * 0.2, child: WaveLogo(size: h * 0.5)),
                        ]),
                ),
              ),
              if (SessionScope.of(context).movingHome)
                HeroClip(
                  key: ValueKey('clip${film.id}'),
                  filmId: film.id,
                  onPlaying: (on) {
                    if (!mounted) return;
                    _moving = on;
                    if (on) return;
                    // Over: the still picture for a moment, then the next.
                    _restart();
                    Timer(const Duration(milliseconds: 1500), () {
                      if (mounted && !_moving && !_paused) {
                        setState(() => _i = (_i + 1) % widget.films.length);
                        _restart();
                      }
                    });
                  },
                ),
              DecoratedBox(
                decoration: BoxDecoration(
                  gradient: LinearGradient(
                    begin: Alignment.centerLeft,
                    end: Alignment.centerRight,
                    colors: phone
                        ? const [Color(0x9908090D), Colors.transparent]
                        : const [Color(0xF008090D), Color(0x9908090D), Colors.transparent],
                    stops: phone ? const [0, 0.7] : const [0, 0.38, 0.72],
                  ),
                ),
              ),
              const DecoratedBox(
                decoration: BoxDecoration(
                  gradient: LinearGradient(
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                    colors: [Color(0x6608090D), Colors.transparent, Color(0xCC08090D), Color(0xFF08090D)],
                    stops: [0, 0.22, 0.78, 1],
                  ),
                ),
              ),
              Positioned(
                left: left,
                bottom: phone ? 30 : 64,
                right: left,
                child: AnimatedSwitcher(
                  duration: const Duration(milliseconds: 600),
                  // Keep the text at the left (the default centred it on wide screens).
                  layoutBuilder: (current, previous) =>
                      Stack(alignment: Alignment.bottomLeft, children: [...previous, ?current]),
                  transitionBuilder: (c, a) => FadeTransition(
                    opacity: a,
                    child: SlideTransition(position: Tween(begin: const Offset(0, 0.08), end: Offset.zero).animate(a), child: c),
                  ),
                  child: ConstrainedBox(
                    key: ValueKey(film.id),
                    constraints: const BoxConstraints(maxWidth: 560),
                    child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                      Text(resume ? tr('Continue watching') : tr('For tonight'),
                          style: const TextStyle(color: Pal.soft, fontSize: 15.5, fontWeight: FontWeight.w500)),
                      const SizedBox(height: 10),
                      if (film.logoUrl != null)
                        TitleArt(
                          url: film.logoUrl!,
                          title: film.title,
                          maxWidth: phone ? 300 : 520,
                          height: phone ? 100 : 150,
                          style: TextStyle(fontFamily: 'Outfit', fontSize: phone ? 36 : 56, fontWeight: FontWeight.w600, letterSpacing: -1.2, height: 1.05),
                        )
                      else
                        Text(film.title, maxLines: 2, style: TextStyle(fontFamily: 'Outfit', fontSize: phone ? 36 : 56, fontWeight: FontWeight.w600, letterSpacing: -1.4, height: 1.05)),
                      const SizedBox(height: 10),
                      Wrap(spacing: 8, runSpacing: 6, children: [
                        for (final m in [
                          if (film.year != null) '${film.year}',
                          if (film.certification != null && film.certification!.isNotEmpty) film.certification!,
                          if (film.runtimeMin != null) '${film.runtimeMin! ~/ 60} h ${film.runtimeMin! % 60} min',
                          if (film.rating != null && film.rating! > 0) '★ ${film.rating!.toStringAsFixed(1)}',
                          if (film.genres != null) ...film.genres!.split(', ').map(genreName).take(phone ? 1 : 2),
                        ])
                          Container(
                            padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 4),
                            decoration: BoxDecoration(color: const Color(0x26FFFFFF), borderRadius: BorderRadius.circular(20)),
                            child: Text(m, style: const TextStyle(fontSize: 13.5, fontWeight: FontWeight.w600, color: Pal.text)),
                          ),
                      ]),
                      if (film.overview != null) ...[
                        const SizedBox(height: 12),
                        Text(film.overview!, maxLines: phone ? 2 : 3, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 15, height: 1.45, color: Color(0xFFD5D5DB))),
                      ],
                      const SizedBox(height: 22),
                      Row(children: [
                        FilledButton.icon(onPressed: () => widget.onPlay(film), icon: const Icon(Icons.play_arrow_rounded, size: 26), label: Text(resume ? tr('Resume') : tr('Play'))),
                        const SizedBox(width: 12),
                        OutlinedButton(onPressed: () => widget.onMore(film), child: Text(tr('More'))),
                      ]),
                    ]),
                  ),
                ),
              ),
              if (widget.top != null) Positioned(left: 0, right: 0, top: 0, child: widget.top!),
              if (widget.films.length > 1)
                // On a phone the moons sit below, clear of the buttons.
                Positioned(
                  right: left,
                  bottom: phone ? 6 : 66,
                  child: Row(children: [
                    for (var j = 0; j < widget.films.length; j++)
                      Semantics(container: true, button: true, selected: j == _i, label: tr('Picture {0} of {1}', [j + 1, widget.films.length]), child: GestureDetector(
                        onTap: () => _go(j),
                        behavior: HitTestBehavior.opaque,
                        // The moon of the picture on show grows full while it is up.
                        child: Padding(
                          padding: const EdgeInsets.all(8),
                          child: j == _i ? _PhaseDot(key: ValueKey('$j ${film.id}'), run: !_moving) : const Moon(0, size: 12),
                        ),
                      )),
                  ]),
                ),
            ]),
          ),
        ),
      ),
    );
  }
}

/// The moon that fills up while a picture is on show (8 seconds).
class _PhaseDot extends StatelessWidget {
  final bool run;
  const _PhaseDot({required this.run, super.key});

  @override
  Widget build(BuildContext context) => Device.lite || !run
      ? const Moon(1, size: 18)
      : TweenAnimationBuilder<double>(
          tween: Tween(begin: 0, end: 1),
          duration: const Duration(seconds: 8),
          builder: (_, v, _) => Moon((v * 24).round() / 24, size: 18),
        );
}

class _Row extends StatelessWidget {
  final String title;
  final double pad;
  final double height;
  final List<Widget> children;
  const _Row({required this.title, required this.pad, required this.height, required this.children});

  @override
  Widget build(BuildContext context) => SliverToBoxAdapter(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Padding(
            padding: Device.isTv ? EdgeInsets.fromLTRB(pad, 14, pad, 6) : EdgeInsets.fromLTRB(pad, 28, pad, 14),
            child: Text(title, style: TextStyle(fontFamily: 'Outfit', fontSize: Device.isTv ? 18 : 22, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
          ),
          SideRow(height: height, pad: pad, itemCount: children.length, itemBuilder: (_, i) => children[i]),
        ]),
      );
}

/// Home · Films · Shows switcher under the top bar.
class _Sections extends StatelessWidget {
  final double pad;
  final int selected;
  final Set<int> hidden;
  final ValueChanged<int> onSelect;
  const _Sections({required this.pad, required this.selected, required this.onSelect, this.hidden = const {}});

  @override
  Widget build(BuildContext context) {
    final labels = [tr('Home'), tr('Films'), tr('Shows'), tr('Live TV'), tr('Discover')];
    final narrow = MediaQuery.sizeOf(context).width < 600;
    // One row that scrolls sideways on a phone, instead of wrapping.
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      padding: EdgeInsets.fromLTRB(pad, 6, pad, 4),
      child: Container(
        padding: const EdgeInsets.all(5),
        decoration: BoxDecoration(color: Pal.float, borderRadius: BorderRadius.circular(30)),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
        for (final (i, label) in labels.indexed)
          if (!hidden.contains(i))
            Padding(
              padding: EdgeInsets.only(right: i == labels.length - 1 ? 0 : 2),
              child: _SectionPill(
                label: label,
                selected: i == selected,
                compact: narrow,
                onTap: () => onSelect(i),
              ),
            ),
      ])),
    );
  }
}

class _SectionPill extends StatefulWidget {
  final String label;
  final bool selected;
  final bool compact;
  final VoidCallback onTap;
  const _SectionPill({required this.label, required this.selected, required this.onTap, this.compact = false});

  @override
  State<_SectionPill> createState() => _SectionPillState();
}

class _SectionPillState extends State<_SectionPill> {
  // The remote's place: a white ring (the pill's own colour hid the
  // usual focus shade, so on a TV you couldn't see where you were).
  bool _focus = false;

  @override
  Widget build(BuildContext context) {
    final selected = widget.selected, compact = widget.compact, label = widget.label;
    if (Device.isTv) {
      // TV: icon and name in the pill; the place you are is white, the
      // remote's place has the ring.
      final icon = _sectionIcons.where((e) => e.$2 == label).firstOrNull?.$1;
      final c = selected ? Pal.black : (_focus ? Colors.white : Pal.soft);
      return Material(
        color: Colors.transparent,
        child: Semantics(container: true, button: true, selected: selected, child: InkWell(
          onTap: widget.onTap,
          onFocusChange: (f) => setState(() => _focus = f),
          borderRadius: BorderRadius.circular(24),
          child: AnimatedContainer(
            duration: const Duration(milliseconds: 220),
            curve: Curves.easeOutCubic,
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
            decoration: BoxDecoration(
              color: selected ? Colors.white : (_focus ? const Color(0x29FFFFFF) : Colors.transparent),
              borderRadius: BorderRadius.circular(24),
              // On the white pill the ring would not show, so it is blue there.
              border: Border.all(color: _focus ? (selected ? Pal.blue : Colors.white) : Colors.transparent, width: 2.5),
            ),
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              if (icon != null) ...[Icon(icon, size: 20, color: c), const SizedBox(width: 8)],
              Text(label, style: TextStyle(fontFamily: 'Inter', fontSize: 15, fontWeight: FontWeight.w600, color: c)),
            ]),
          ),
        )),
      );
    }
    return Material(
        color: Colors.transparent,
        child: Semantics(container: true, button: true, selected: selected, child: InkWell(
          onTap: widget.onTap,
          onFocusChange: (f) => setState(() => _focus = f),
          borderRadius: BorderRadius.circular(999),
          child: AnimatedContainer(
            duration: const Duration(milliseconds: 260),
            curve: Curves.easeOutCubic,
            padding: EdgeInsets.symmetric(horizontal: compact ? 16 : 20, vertical: 10),
            decoration: BoxDecoration(
              color: selected ? Colors.white : (_focus ? Pal.glassHigh : Pal.glass),
              borderRadius: BorderRadius.circular(999),
              border: Border.all(color: _focus ? (selected ? const Color(0xFF8A8A92) : Colors.white) : Colors.transparent, width: 2.5),
            ),
            child: AnimatedDefaultTextStyle(
              duration: const Duration(milliseconds: 260),
              style: TextStyle(
                fontFamily: 'Inter',
                fontSize: 15,
                fontWeight: FontWeight.w600,
                color: selected ? Colors.black : Colors.white,
              ),
              child: Text(label),
            ),
          ),
        )),
      );
  }
}

/// "Your request is here", shown once to the person who asked.
class _ArrivedBanner extends StatelessWidget {
  final RequestInfo request;
  final double pad;
  final VoidCallback onOpen;
  final VoidCallback onDismiss;
  const _ArrivedBanner({required this.request, required this.pad, required this.onOpen, required this.onDismiss});

  @override
  Widget build(BuildContext context) => Padding(
        padding: EdgeInsets.fromLTRB(pad, 14, pad, 0),
        child: Reveal(
          index: 0,
          child: Material(
            color: Pal.glassHigh,
            borderRadius: BorderRadius.circular(22),
            clipBehavior: Clip.antiAlias,
            child: InkWell(
              onTap: onOpen,
              child: Padding(
                padding: const EdgeInsets.all(12),
                child: Row(children: [
                  ClipRRect(
                    borderRadius: BorderRadius.circular(12),
                    child: SizedBox(width: 44, height: 66, child: Art(request.posterUrl, icon: request.isShow ? Icons.tv_rounded : Icons.movie_outlined)),
                  ),
                  const SizedBox(width: 16),
                  Expanded(
                    child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                      Text(tr('YOUR REQUEST IS HERE'), style: TextStyle(color: Pal.quiet, fontSize: 11.5, letterSpacing: 1.6, fontWeight: FontWeight.w600)),
                      const SizedBox(height: 4),
                      Text(request.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w600)),
                    ]),
                  ),
                  FilledButton(onPressed: onOpen, child: Text(request.isShow ? tr('Watch') : tr('Play'))),
                  const SizedBox(width: 6),
                  IconButton(tooltip: tr('Dismiss'), onPressed: onDismiss, icon: const Icon(Icons.close_rounded, color: Pal.quiet)),
                ]),
              ),
            ),
          ),
        ),
      );
}

/// Away from the server: the app shows what it saved last time.
class _OfflineNote extends StatelessWidget {
  final double pad;
  final VoidCallback onRetry;
  const _OfflineNote({required this.pad, required this.onRetry});

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: EdgeInsets.fromLTRB(pad, 6, pad, 6),
      child: Container(
        padding: const EdgeInsets.fromLTRB(16, 8, 8, 8),
        decoration: BoxDecoration(color: Colors.white.withValues(alpha: 0.06), borderRadius: BorderRadius.circular(14)),
        child: Row(children: [
          const Icon(Icons.cloud_off_rounded, size: 18, color: Pal.quiet),
          const SizedBox(width: 10),
          Expanded(
            child: Text(tr("Can't reach your server right now. This is what was here last time; downloads still play."),
                style: TextStyle(color: Pal.quiet, fontSize: 13)),
          ),
          TextButton(onPressed: onRetry, child: Text(tr('Try again'))),
        ]),
      ),
    );
  }
}


List<(IconData, String)> get _sectionIcons => [
  (Icons.home_rounded, tr('Home')),
  (Icons.movie_rounded, tr('Films')),
  (Icons.tv_rounded, tr('Shows')),
  (Icons.live_tv_rounded, tr('Live TV')),
  (Icons.explore_rounded, tr('Discover')),
  (Icons.dns_rounded, tr('Server')),
];

/// Only Keepers have it; it opens the server's own page.
const _serverTab = 5;

/// The menu's items with the white pill that slides to the chosen one.
class _SlidingPill extends StatefulWidget {
  final int selected;
  final Set<int> hidden;
  final ValueChanged<int> onSelect;
  /// Phones: an icon above a small name, sharing the whole width.
  final bool phone;
  /// Narrow windows: icons only, with a name on the chosen one.
  final bool short;
  const _SlidingPill({required this.selected, required this.hidden, required this.onSelect, this.phone = false, this.short = false});

  @override
  State<_SlidingPill> createState() => _SlidingPillState();
}

class _SlidingPillState extends State<_SlidingPill> {
  final _keys = [for (var i = 0; i < _sectionIcons.length; i++) GlobalKey()];
  final _row = GlobalKey();
  (double, double)? _at;
  int? _hover;

  /// Where the chosen item is, known once it has been laid out.
  void _measure() {
    if (!mounted) return;
    final row = _row.currentContext?.findRenderObject() as RenderBox?;
    final item = _keys[widget.selected].currentContext?.findRenderObject() as RenderBox?;
    if (row == null || item == null || !row.hasSize || !item.hasSize) return;
    final at = (item.localToGlobal(Offset.zero, ancestor: row).dx, item.size.width);
    if (at != _at) setState(() => _at = at);
  }

  @override
  Widget build(BuildContext context) {
    WidgetsBinding.instance.addPostFrameCallback((_) => _measure());
    final h = widget.phone ? 54.0 : 46.0;
    final at = _at;
    Widget item(int i, IconData icon, String label) {
      final on = i == widget.selected;
      // Before the first measuring the item brings its own white.
      final c = on ? Pal.black : (_hover == i ? Colors.white : Pal.soft);
      final Widget face;
      if (widget.phone) {
        face = Column(mainAxisAlignment: MainAxisAlignment.center, children: [
          Icon(icon, size: 22, color: c),
          const SizedBox(height: 2),
          Text(label, maxLines: 1, softWrap: false, overflow: TextOverflow.fade, style: TextStyle(fontSize: 10.5, fontWeight: FontWeight.w600, color: c)),
        ]);
      } else if (widget.short) {
        face = Row(mainAxisSize: MainAxisSize.min, children: [
          Icon(icon, size: 21, color: c),
          if (on) ...[const SizedBox(width: 8), Text(label, style: TextStyle(fontSize: 14.5, fontWeight: FontWeight.w600, color: c))],
        ]);
      } else {
        face = Center(widthFactor: 1, child: Text(label, style: TextStyle(fontSize: 15, fontWeight: FontWeight.w600, color: c)));
      }
      final button = Semantics(
        container: true,
        button: true,
        selected: on,
        label: label,
        excludeSemantics: true,
        child: InkWell(
          onTap: () => widget.onSelect(i),
          onHover: (v) => setState(() => _hover = v ? i : null),
          borderRadius: BorderRadius.circular(h / 2),
          child: Container(
            key: _keys[i],
            height: h,
            padding: EdgeInsets.symmetric(horizontal: widget.phone ? 2 : (widget.short ? 14 : 20)),
            decoration: on && at == null ? BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(h / 2)) : null,
            child: face,
          ),
        ),
      );
      return widget.phone ? Expanded(child: button) : button;
    }

    return Material(
      color: Pal.float,
      elevation: widget.phone ? 12 : 0,
      shadowColor: Colors.black,
      borderRadius: BorderRadius.circular(h),
      child: Padding(
        padding: const EdgeInsets.all(5),
        child: NotificationListener<SizeChangedLayoutNotification>(
          onNotification: (_) {
            WidgetsBinding.instance.addPostFrameCallback((_) => _measure());
            return true;
          },
          child: SizeChangedLayoutNotifier(
            child: Stack(key: _row, children: [
              if (at != null)
                AnimatedPositioned(
                  duration: const Duration(milliseconds: 420),
                  curve: Curves.easeOutQuint,
                  left: at.$1,
                  width: at.$2,
                  top: 0,
                  height: h,
                  child: DecoratedBox(decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(h / 2))),
                ),
              Row(mainAxisSize: widget.phone ? MainAxisSize.max : MainAxisSize.min, children: [
                for (final (i, (icon, label)) in _sectionIcons.indexed)
                  if (!widget.hidden.contains(i)) item(i, icon, label),
              ]),
            ]),
          ),
        ),
      ),
    );
  }
}

/// Wide windows: the logo, the menu pill and search, Cast and the account,
/// floating over the top of the page.
class _TopPill extends StatelessWidget {
  static const height = 92.0;
  final double pad;
  final ScrollController scroll;
  final int selected;
  final Set<int> hidden;
  final String name;
  final VoidCallback onSearch;
  final ValueChanged<int> onSelect;
  const _TopPill({required this.pad, required this.scroll, required this.selected, required this.hidden, required this.name, required this.onSearch, required this.onSelect});

  @override
  Widget build(BuildContext context) {
    final w = MediaQuery.sizeOf(context).width;
    return Stack(children: [
      // Darker behind it once the page has moved, so posters don't clash.
      Positioned.fill(
        child: IgnorePointer(
          child: ListenableBuilder(
            listenable: scroll,
            builder: (_, _) => AnimatedOpacity(
              opacity: scroll.hasClients && scroll.positions.length == 1 && scroll.offset > 30 ? 1 : 0,
              duration: const Duration(milliseconds: 300),
              child: const DecoratedBox(
                decoration: BoxDecoration(
                  gradient: LinearGradient(
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                    colors: [Pal.black, Color(0xCC08090D), Color(0x0008090D)],
                    stops: [0, .55, 1],
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
      SafeArea(
        bottom: false,
        child: Padding(
          padding: EdgeInsets.fromLTRB(pad, 18, pad, 26),
          child: Row(children: [
            Expanded(
              child: Row(children: [
                const WaveLogo(size: 38),
                if (w >= 1180) ...[const SizedBox(width: 14), const Flexible(child: Wordmark(size: 28))],
              ]),
            ),
            _SlidingPill(selected: selected, hidden: hidden, onSelect: onSelect, short: w < 1000),
            Expanded(
              child: Row(mainAxisAlignment: MainAxisAlignment.end, children: [
                const CastButton(),
                const SizedBox(width: 4),
                _SearchButton(onTap: onSearch),
                const SizedBox(width: 10),
                _AccountButton(name: name),
              ]),
            ),
          ]),
        ),
      ),
    ]);
  }
}

/// Phones: the same pill along the bottom, within reach of a thumb.
class _BottomBar extends StatelessWidget {
  final int selected;
  final Set<int> hidden;
  final ValueChanged<int> onSelect;
  const _BottomBar({required this.selected, required this.hidden, required this.onSelect});

  @override
  Widget build(BuildContext context) => SafeArea(
        top: false,
        minimum: const EdgeInsets.only(bottom: 10),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 10),
          child: _SlidingPill(selected: selected, hidden: hidden, onSelect: onSelect, phone: true),
        ),
      );
}


/// Grey shapes where Home's picture and rows will be, softly pulsing,
/// so the first frame already looks like the app.
class _Skeleton extends StatefulWidget {
  final double pad;
  final bool hero;
  const _Skeleton({required this.pad, required this.hero});

  @override
  State<_Skeleton> createState() => _SkeletonState();
}

class _SkeletonState extends State<_Skeleton> with SingleTickerProviderStateMixin {
  late final _pulse = AnimationController(vsync: this, duration: const Duration(milliseconds: 1100))..repeat(reverse: true);

  @override
  void dispose() {
    _pulse.dispose();
    super.dispose();
  }

  Widget _box(double w, double h, [double r = 22]) => Container(
        width: w,
        height: h,
        decoration: BoxDecoration(color: const Color(0x14FFFFFF), borderRadius: BorderRadius.circular(r)),
      );

  @override
  Widget build(BuildContext context) {
    final size = MediaQuery.sizeOf(context);
    final phone = size.width < 700;
    final pad = widget.pad;
    final poster = Device.isTv ? 128.0 : (phone ? 120.0 : 150.0);
    Widget row(double w, double h) => Padding(
          padding: EdgeInsets.fromLTRB(pad, 28, 0, 0),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            _box(180, 18, 9),
            const SizedBox(height: 14),
            SizedBox(
              height: h,
              child: ListView(
                scrollDirection: Axis.horizontal,
                physics: const NeverScrollableScrollPhysics(),
                children: [for (var i = 0; i < 12; i++) Padding(padding: const EdgeInsets.only(right: 16), child: _box(w, h))],
              ),
            ),
          ]),
        );
    return FadeTransition(
      opacity: Tween(begin: 0.55, end: 1.0).animate(CurvedAnimation(parent: _pulse, curve: Curves.easeInOut)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        if (widget.hero)
          Container(
            height: phone ? (size.height * 0.68).clamp(420.0, 640.0) : (size.height * 0.8).clamp(460.0, 860.0),
            padding: EdgeInsets.fromLTRB(phone ? 22 : pad + 8, 0, 0, phone ? 30 : 64),
            decoration: const BoxDecoration(
              gradient: LinearGradient(begin: Alignment.topCenter, end: Alignment.bottomCenter, colors: [Color(0x0FFFFFFF), Color(0x00FFFFFF)]),
            ),
            alignment: Alignment.bottomLeft,
            child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
              _box(140, 12, 6),
              const SizedBox(height: 14),
              _box(phone ? 240 : 420, phone ? 40 : 56, 10),
              const SizedBox(height: 14),
              _box(phone ? 200 : 320, 20, 6),
              const SizedBox(height: 18),
              Row(children: [_box(120, 46, 23), const SizedBox(width: 12), _box(96, 46, 23)]),
            ]),
          ),
        row(Device.isTv || phone ? 300 : 380, (Device.isTv || phone ? 300 : 380) * 9 / 16),
        row(poster, poster * 1.5),
      ]),
    );
  }
}
