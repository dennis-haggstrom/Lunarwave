import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../plain.dart';
import '../cast.dart';
import '../device.dart';
import 'screen_scale.dart';
import 'whats_new.dart';
import 'profiles.dart';
import 'search.dart';
import '../downloads.dart';
import '../problems.dart';
import '../rust/api/palantiri.dart';
import '../home_rows.dart';
import '../mine.dart';
import 'hero_clip.dart';
import 'letters.dart';
import 'library_filter.dart';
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
import '../tv_home.dart';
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

  /// The Films/Shows heading line. Phones: only the Filter button (which has
  /// the sorting too; search is at the top). TVs: the letters and Filter.
  /// Computers: search, A–Z / New / Year and Filter.
  List<Widget> _headingWithTools(String title, int shown, int all, double pad, {required Widget sort, required Widget filter, required List<(String, int)> letters}) {
    final many = shown == all ? '$all' : tr('{0} of {1}', [shown, all]);
    if (Device.isTv || context.narrow) {
      return [
        SliverToBoxAdapter(child: _heading(title, many, pad, filter, between: letters.isEmpty || !Device.isTv ? null : LetterRow(letters: letters, onGo: _goTo))),
      ];
    }
    final room = MediaQuery.sizeOf(context).width - _Rail.width - pad * 2;
    // One line for all of it, or the search below.
    final oneLine = room > 330 + 440 * context.textGrowth;
    return [
      SliverToBoxAdapter(child: _heading(title, many, pad, Row(mainAxisSize: MainAxisSize.min, children: [
        if (oneLine) ...[_searchField(width: 240), const SizedBox(width: 12), sort, const SizedBox(width: 12)],
        filter,
      ]))),
      if (!oneLine) SliverToBoxAdapter(child: Padding(padding: EdgeInsets.fromLTRB(pad, 0, pad, 16), child: _searchField())),
    ];
  }

  final _filmFilter = LibraryFilter(shows: false), _showFilter = LibraryFilter(shows: true);

  Future<void> _openFilter({required bool shows}) async {
    await openFilter(
      context,
      // Known from the last time by now; the box shows what is new as it comes.
      formats: Formats.load(SessionScope.read(context)),
      filter: shows ? _showFilter : _filmFilter,
      kinds: kindsIn(shows ? (_shows ?? const []).map((x) => x.genres) : (_all ?? const []).map((x) => x.genres)),
      sort: () => shows ? _showSort : _sort,
      onSort: (v) => _sortBy(v, shows: shows),
      left: () => shows ? _shownShows().length : _shownFilms().length,
      onChanged: () {
        if (mounted) setState(() {});
      },
    );
  }

  void _sortBy(String v, {required bool shows}) {
    setState(() => shows ? _showSort = v : _sort = v);
    unawaited(_load());
  }

  List<Film> _shownFilms() => [for (final f in _all ?? const <Film>[]) if (_matches(f.title) && _filmFilter.film(f)) f];
  List<ShowInfo> _shownShows() => [for (final x in _shows ?? const <ShowInfo>[]) if (_matches(x.title) && _showFilter.show(x)) x];

  /// The letters of the list on screen, when it is in that order.
  List<(String, int)> _letters(List<String> Function() titles, String sort, int count) =>
      sort != 'title' || count < lettersFrom ? const [] : lettersOf(titles());

  /// Where the grid of posters is on the page: its start, how many across,
  /// and how high a row is (told by the grid when it is laid out).
  (double, int, double)? _gridAt;
  /// The poster a letter goes to on a TV; the remote is put on it.
  int? _goal;
  final _goalNode = FocusNode(debugLabel: 'first of a letter', canRequestFocus: false, skipTraversal: true);

  void _goTo(int i) {
    final at = _gridAt;
    if (at == null || !_scroll.hasClients) return;
    final to = at.$1 + (i ~/ at.$2) * at.$3 - (Device.isTv ? 24 : 12 + MediaQuery.paddingOf(context).top);
    _scroll.jumpTo(to.clamp(0.0, _scroll.position.maxScrollExtent));
    if (!Device.isTv) return;
    setState(() => _goal = i);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _goalNode.traversalDescendants.firstOrNull?.requestFocus();
    });
  }
  HomeView? _home;
  List<Film>? _all;
  List<ShowInfo>? _shows;
  String _sort = 'title';
  String _showSort = 'title';
  int _section = 0; // 0 home, 1 films, 2 shows, 3 live TV, 4 discover

  /// Sections this person has no access to (the Admin decides).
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
    HomeRows.instance.load(SessionScope.of(context));
  }

  @override
  void initState() {
    super.initState();
    Mine.instance.addListener(_mineChanged);
    HomeRows.instance.addListener(_mineChanged);
    if (Device.isTv) _back;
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
    HomeRows.named(home.shelves);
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
        unawaited(TvHome.show(s, h));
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
      unawaited(Formats.load(s));
      if (!mounted) return;
      setState(() {
        _fill(results[0] as HomeView, results[1] as List<Film>, results[2] as List<ShowInfo>);
        _error = null;
        _offline = false;
      });
      unawaited(TvHome.show(s, _home!));
      if (_askedWho || !s.askWho) unawaited(_openPressed());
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
      // only one person has a sign-in here: an Admin's can become anyone.)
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

  /// Google TV: pressed in the TV's own Continue watching, so play it, over
  /// whatever page the app was on.
  Future<void> _openPressed() async {
    final s = SessionScope.read(context);
    final what = await TvHome.opened(s);
    if (what == null || !mounted) return;
    try {
      final item = what.$1 == MediaKind.movie
          ? Playable.film(await s.film(what.$2))
          : Playable.episode((await s.episode(what.$2)).episode);
      if (!mounted) return;
      final nav = Navigator.of(context)..popUntil((r) => r.isFirst);
      await nav.push(MaterialPageRoute<void>(builder: (_) => PlayerPage(item: item, resume: true)));
      if (mounted) unawaited(_refresh());
    } catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(plain(e))));
    }
  }

  late final AppLifecycleListener _back = AppLifecycleListener(onResume: () {
    if (mounted && _home != null && (_askedWho || !SessionScope.read(context).askWho)) unawaited(_openPressed());
  });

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

  Widget _heading(String title, String count, double pad, Widget trailing, {Widget? between}) => Padding(
        padding: Device.isTv ? EdgeInsets.fromLTRB(pad, 8, pad, 10) : EdgeInsets.fromLTRB(pad, context.low ? 0 : 22, pad, context.low ? 12 : 20),
        child: Row(children: [
          Text(title, style: TextStyle(fontFamily: 'Outfit', fontSize: pageTitleSize(context), fontWeight: FontWeight.w600, letterSpacing: -0.3)),
          const SizedBox(width: 12),
          Text(count, style: const TextStyle(color: Pal.quiet, fontSize: 16)),
          if (between == null) const Spacer() else ...[const SizedBox(width: 18), Expanded(child: between), const SizedBox(width: 14)],
          trailing,
        ]),
      );

  Widget _grid(int count, double pad, Widget Function(int) item) => SliverPadding(
        padding: EdgeInsets.fromLTRB(pad, 0, pad, 48),
        sliver: SliverLayoutBuilder(builder: (context, box) {
          final grid = Device.isTv
              ? tvGrid(box.crossAxisExtent, MediaQuery.textScalerOf(context))
              // Bigger posters on a big window, three across on a phone (two
              // when chosen, or when large text needs the room).
              : posterGrid(box.crossAxisExtent,
                  largest: _posterW(context) + 20,
                  text: posterText(context),
                  three: context.narrow && context.textGrowth < 1.4 && !SessionScope.of(context).bigPosters);
          _gridAt = (box.precedingScrollExtent, grid.crossAxisCount, grid.mainAxisExtent! + grid.mainAxisSpacing);
          return SliverGrid(
            gridDelegate: grid,
            delegate: SliverChildBuilderDelegate((context, i) {
              final card = Reveal(index: i % 12, child: item(i));
              return i == _goal ? Focus(focusNode: _goalNode, child: card) : card;
            }, childCount: count),
          );
        }),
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

  List<Widget> _homeSlivers(HomeView home, List<Film> spotlight, double pad, double end) {
    final session = SessionScope.of(context);
    final resumeW = Device.isTv || MediaQuery.sizeOf(context).width < 900 ? 300.0 : 380.0;
    // On a TV the posters are a little smaller, so a whole row with its
    // heading fits below the details (a 1080p TV is 960x540 for the app).
    final pw = _posterW(context);
    final posterRow = pw * 1.5 + (Device.isTv ? 4 : posterText(context) + 6);
    final rows = <String, Widget>{
      if (home.continueWatching.isNotEmpty)
        'continue': _Row(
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
        'mylist': _Row(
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
      if (Downloads.supported) 'downloads': SliverToBoxAdapter(child: DownloadsRow(pad: pad)),
      if (home.nextUp.isNotEmpty)
        'nextup': _Row(
          title: tr('Next up'),
          pad: pad,
          height: 300 * 9 / 16 + 12,
          children: [
            for (final (i, e) in home.nextUp.indexed) Reveal(index: i, child: EpisodeCard(episode: e, onTap: () => _playEpisode(e), onRest: () => WarmPlayer.load(SessionScope.read(context), Playable.episode(e)))),
          ],
        ),
      if (home.recentlyAdded.isNotEmpty)
        'recent': _Row(
          title: tr('Recently added films'),
          pad: pad,
          height: posterRow,
          children: [
            for (final (i, f) in home.recentlyAdded.indexed) Reveal(index: i, child: PosterCard(film: f, width: pw, hero: 'new${f.id}', onTap: () => _open(f, hero: 'new${f.id}'))),
          ],
        ),
      if (home.newShows.isNotEmpty)
        'newshows': _Row(
          title: tr('New shows'),
          pad: pad,
          height: posterRow,
          children: [
            for (final (i, s) in home.newShows.indexed) Reveal(index: i, child: ShowCard(show: s, width: pw, onTap: () => _openShow(s))),
          ],
        ),
      if (home.collections.isNotEmpty)
        'collections': _Row(
          title: tr('Collections'),
          pad: pad,
          height: posterRow,
          children: [
            for (final (i, c) in home.collections.indexed)
              Reveal(index: i, child: CollectionCard(collection: c, width: pw, onTap: () => _openCollection(c))),
          ],
        ),
      for (final shelf in home.shelves)
        shelf.id: _Row(
          title: shelf.title,
          pad: pad,
          height: posterRow,
          children: [
            for (final (i, f) in shelf.films.indexed) Reveal(index: i, child: PosterCard(film: f, width: pw, hero: '${shelf.id}${f.id}', onTap: () => _open(f, hero: '${shelf.id}${f.id}'))),
          ],
        ),
    };
    // (A row from a newer server than this app comes last.)
    final order = [...HomeRows.instance.order, for (final id in rows.keys) if (!HomeRows.all.contains(id)) id];
    return [
      for (final r in _arrived)
        SliverToBoxAdapter(
          child: _ArrivedBanner(
            request: r,
            pad: pad,
            end: end,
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
            end: end,
            onPlay: _play,
            onMore: _open,
            // Phones: the top bar lies on the picture and scrolls away with it.
            top: context.narrow
                ? _TopBar(name: session.user?.name ?? '', onSignOut: session.signOut, pad: pad, account: true, onSearch: _openSearch)
                : null,
          ),
        ),
      for (final id in order)
        if (HomeRows.instance.shows(id)) ?rows[id],
      const SliverToBoxAdapter(child: SizedBox(height: 48)),
    ];
  }

  List<Widget> _filmSlivers(double pad) {
    final every = _all?.length ?? 0;
    final all = _shownFilms();
    final sort = _sort;
    final filter = _filmFilter;
    return [
      ..._headingWithTools(
        tr('Films'),
        all.length,
        every,
        pad,
        sort: _sortButtons(sort, (v) => _sortBy(v, shows: false)),
        filter: FilterButton(on: filter.on, onTap: () => _openFilter(shows: false)),
        letters: _letters(() => [for (final x in all) x.title], sort, all.length),
      ),
      if (every == 0)
        _empty(tr('No films yet. The server scans your Movies folder on start and every hour.'), pad, action: tr('Request a film'))
      else if (all.isEmpty && filter.on > 0)
        _nothingFits(pad, filter)
      else if (all.isEmpty)
        _empty(tr('No film matches “{0}”. It may be one to request.', [_query.trim()]), pad, action: tr('Look in Discover'))
      else
        _grid(all.length, pad, (i) => PosterCard(film: all[i], width: double.infinity, tvTitle: true, hero: 'all${all[i].id}', onTap: () => _open(all[i], hero: 'all${all[i].id}'))),
    ];
  }

  List<Widget> _showSlivers(double pad) {
    final every = _shows?.length ?? 0;
    final all = _shownShows();
    final sort = _showSort;
    final filter = _showFilter;
    return [
      ..._headingWithTools(
        tr('Shows'),
        all.length,
        every,
        pad,
        sort: _sortButtons(sort, (v) => _sortBy(v, shows: true)),
        filter: FilterButton(on: filter.on, onTap: () => _openFilter(shows: true)),
        letters: _letters(() => [for (final x in all) x.title], sort, all.length),
      ),
      if (every == 0)
        _empty(tr('No shows yet. The server scans your TV folder on start and every hour.'), pad, action: tr('Request a show'))
      else if (all.isEmpty && filter.on > 0)
        _nothingFits(pad, filter)
      else if (all.isEmpty)
        _empty(tr('No show matches “{0}”. It may be one to request.', [_query.trim()]), pad, action: tr('Look in Discover'))
      else
        _grid(all.length, pad, (i) => ShowCard(show: all[i], width: double.infinity, tvTitle: true, onTap: () => _openShow(all[i]))),
    ];
  }

  Widget _nothingFits(double pad, LibraryFilter filter) => SliverToBoxAdapter(
        child: Padding(
          padding: EdgeInsets.symmetric(horizontal: pad, vertical: 40),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(tr('Nothing fits everything you chose.'), style: const TextStyle(color: Pal.quiet, fontSize: 15)),
            const SizedBox(height: 16),
            FilledButton(onPressed: () => setState(filter.clear), child: Text(tr('Clear the filter'))),
          ]),
        ),
      );

  @override
  void dispose() {
    Mine.instance.removeListener(_mineChanged);
    HomeRows.instance.removeListener(_mineChanged);
    language.removeListener(_languageChanged);
    if (Device.isTv) _back.dispose();
    _retry?.cancel();
    _scroll.dispose();
    _goalNode.dispose();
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
      _gridAt = null;
      _goal = null;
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
    } else {
      // A list not seen before opens at its top, however far down the page
      // before it was.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && _scroll.hasClients && _section == i) _scroll.jumpTo(0);
      });
    }
  }

  static List<Widget> _beside(bool rail, List<Widget> slivers) =>
      rail ? [UnderMenu(left: 0, child: SliverPadding(padding: const EdgeInsets.only(left: _Rail.width), sliver: SliverMainAxisGroup(slivers: slivers)))] : slivers;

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
    final wide = !context.narrow;
    // The side menu lies over the left edge; the rows start clear of it
    // while the big picture runs underneath.
    final rail = !tv && ready && wide;
    final end = width > 900 ? 56.0 : 22.0;
    final pad = end + (rail ? _Rail.width : 0);

    final topBar = _TopBar(
        name: session.user?.name ?? '', onSignOut: session.signOut, pad: pad, account: home == null || _error != null || !wide,
        onSearch: home != null && _error == null && !wide ? _openSearch : null);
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
    // scrolls with the page. Wide windows have the side menu instead.
    final floatBar = !tv && ready && !wide && shownNow == 0 && spotlight.isNotEmpty;
    final list = CustomScrollView(
      controller: _scroll,
      // Computers and phones: posters a screen or two ahead start loading early.
      scrollCacheExtent: Device.isTv ? null : const ScrollCacheExtent.viewport(1.5),
      slivers: [
        if (!tv && !rail && !floatBar) SliverToBoxAdapter(child: topBar),
        if (rail && !(shownNow == 0 && spotlight.isNotEmpty)) SliverToBoxAdapter(child: SizedBox(height: 22 + MediaQuery.paddingOf(context).top)),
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
            // These start beside the side menu and use the rest of the width.
            1 => _beside(rail, _filmSlivers(end)),
            2 => _beside(rail, _showSlivers(end)),
            3 => _beside(rail, [LiveTvSection(pad: end)]),
            // Here pictures run on under the menu as the rows are scrolled.
            4 => [DiscoverSection(pad: pad, end: end, onOpen: _openLibrary)],
            _ => _homeSlivers(home, spotlight, pad, end),
          },
          if (tv) const SliverToBoxAdapter(child: SizedBox(height: 240)),
          // Phones: the last row clears the menu that floats at the bottom.
          if (!tv && !wide) SliverToBoxAdapter(child: SizedBox(height: 70 + MediaQuery.paddingOf(context).bottom)),
        ],
      ],
    );

    // TV Home: what the rows start on before the remote has touched anything.
    // Films and Shows have no big picture, so more posters fit.
    final shown = _shownSection(session);
    final Object? first = home == null || _error != null || shown != 0
        ? null
        : spotlight.firstOrNull ?? home.recentlyAdded.firstOrNull;
    final hero = tv && first != null;
    final screenH = MediaQuery.sizeOf(context).height;

    // Phones and computers: the letters down the side of Films and Shows.
    final stripFor = tv || !ready
        ? const <(String, int)>[]
        : switch (shown) {
            1 => _letters(() => [for (final f in _shownFilms()) f.title], _sort, _shownFilms().length),
            2 => _letters(() => [for (final x in _shownShows()) x.title], _showSort, _shownShows().length),
            _ => const <(String, int)>[],
          };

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
                      padding: EdgeInsets.fromLTRB(pad, 24, pad, 2), // TVs may cut off the edge
                      child: Row(children: [
                        const WaveLogo(size: 38),
                        const SizedBox(width: 10),
                        Expanded(child: sections ?? const SizedBox(height: 56)),
                        _SearchButton(onTap: _openSearch),
                        const SizedBox(width: 10),
                        const _SettingsButton(),
                        const SizedBox(width: 10),
                        _AccountButton(name: session.user?.name ?? ''),
                      ]),
                    ),
                  ),
                  if (hero) TvDetails(height: (screenH * 0.35).clamp(130.0, 280.0), pad: pad, fallback: first),
                  Expanded(
                    // (No soft edge under the bar: it had the TV draw all of
                    // the list twice, for something only seen while it moves.)
                    child: list,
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
                      // The letters stand where the scroll bar would be.
                      child: ScrollConfiguration(
                        behavior: ScrollConfiguration.of(context).copyWith(scrollbars: stripFor.isEmpty),
                        child: UnderMenu(left: rail ? _Rail.width : 0, child: list),
                      ),
                    ),
                  ]),
                ),
                if (stripFor.isNotEmpty)
                  Positioned(
                    // In the edge beside the posters, never over them.
                    right: ((end - LetterStrip.width) / 2).clamp(0.0, 14.0),
                    top: MediaQuery.paddingOf(context).top + (wide ? 90 : 140),
                    bottom: MediaQuery.paddingOf(context).bottom + (wide ? 24 : 84),
                    width: LetterStrip.width,
                    child: LetterStrip(letters: stripFor, onGo: _goTo),
                  ),
                if (rail)
                  Positioned(left: 0, top: 0, bottom: 0, child: _Rail(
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
            SizedBox(width: MediaQuery.sizeOf(context).width < 360 ? 6 : 12),
            const Expanded(child: FittedBox(fit: BoxFit.scaleDown, alignment: Alignment.centerLeft, child: Wordmark(size: 25))),
            const SizedBox(width: 8),
            // Wide windows have it on the tabs line instead.
            if (account) const CastButton(),
            if (onSearch != null) ...[_SearchButton(onTap: onSearch!), const SizedBox(width: 10)],
            if (account) const _SettingsButton() else const SizedBox(height: 40),
          ]),
        ),
      );
}

class _SearchButton extends StatelessWidget {
  final VoidCallback onTap;
  const _SearchButton({required this.onTap});

  @override
  Widget build(BuildContext context) => _RoundButton(icon: Icons.search_rounded, label: tr('Search'), onTap: onTap);
}

class _SettingsButton extends StatelessWidget {
  const _SettingsButton();

  @override
  Widget build(BuildContext context) => _RoundButton(icon: Icons.settings_rounded, label: tr('Settings'), onTap: () => SettingsPage.open(context));
}

class _RoundButton extends StatelessWidget {
  final IconData icon;
  final String label;
  final VoidCallback onTap;
  const _RoundButton({required this.icon, required this.label, required this.onTap});

  @override
  Widget build(BuildContext context) => Tooltip(
        message: label,
        child: Material(
          color: Pal.float,
          shape: const CircleBorder(),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: onTap,
            focusColor: const Color(0x55FFFFFF),
            child: SizedBox(width: 44, height: 44, child: Icon(icon, size: 22, color: Colors.white)),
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
            decoration: const FadeBox(gradient: SoftFade(begin: Alignment.topLeft, end: Alignment.bottomRight, colors: Pal.waveColors)),
            child: InkWell(
            onTap: () => SettingsPage.open(context),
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
  /// Free at the right edge ([pad] also clears the side menu).
  final double end;
  const _Spotlight({required this.films, required this.pad, required this.end, required this.onPlay, required this.onMore, this.top});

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
    final low = context.low;
    // Small text and buttons; the page may still have the side menu.
    final phone = size.width < 700 || low;
    final h = _spotlightHeight(context);
    final left = widget.pad;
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
                          child: WideArt(child: Poster(film, wide: true, label: false, imageWidth: screenImageWidth(context))),
                        )
                      : Stack(fit: StackFit.expand, children: [
                          const ColoredBox(color: Color(0xFF0E1018)),
                          Positioned(right: h * 0.12, top: h * 0.2, child: WaveLogo(size: h * 0.5)),
                        ]),
                ),
              ),
              if (SessionScope.of(context).movingHome)
                WideArt(child: HeroClip(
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
                )),
              DecoratedBox(
                decoration: FadeBox(
                  gradient: SoftFade(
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
                decoration: FadeBox(
                  gradient: SoftFade(
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                    colors: [Color(0x6608090D), Colors.transparent, Color(0xCC08090D), Color(0xFF08090D)],
                    stops: [0, 0.22, 0.78, 1],
                  ),
                ),
              ),
              Positioned(
                left: left,
                bottom: low ? 14 : phone ? 44 : 64,
                right: widget.end,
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
                      SizedBox(height: low ? 4 : 10),
                      if (film.logoUrl != null)
                        TitleArt(
                          url: film.logoUrl!,
                          title: film.title,
                          maxWidth: phone ? 300 : 520,
                          height: low ? 56 : phone ? 100 : 150,
                          style: TextStyle(fontFamily: 'Outfit', fontSize: phone ? 36 : 56, fontWeight: FontWeight.w600, letterSpacing: -1.2, height: 1.05),
                        )
                      else
                        Text(film.title, maxLines: low ? 1 : 2, overflow: TextOverflow.ellipsis, style: TextStyle(fontFamily: 'Outfit', fontSize: phone ? (low ? 32 : 36) : 56, fontWeight: FontWeight.w600, letterSpacing: -1.4, height: 1.05)),
                      const SizedBox(height: 10),
                      Wrap(spacing: 8, runSpacing: 6, children: [
                        for (final m in [
                          if (film.year != null) '${film.year}',
                          if (film.certification != null && film.certification!.isNotEmpty) film.certification!,
                          if (film.runtimeMin != null) '${film.runtimeMin! ~/ 60} h ${film.runtimeMin! % 60} min',
                          if (film.rating != null && film.rating! > 0) '★ ${film.rating!.toStringAsFixed(1)}',
                          if (film.genres != null) ...film.genres!.split(', ').map(genreName).take(phone && !low ? 1 : 2),
                        ])
                          Container(
                            padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 4),
                            decoration: BoxDecoration(color: const Color(0x26FFFFFF), borderRadius: BorderRadius.circular(20)),
                            child: Text(m, style: const TextStyle(fontSize: 13.5, fontWeight: FontWeight.w600, color: Pal.text)),
                          ),
                      ]),
                      if (film.overview != null) ...[
                        SizedBox(height: low ? 8 : 12),
                        Text(film.overview!, maxLines: low ? 1 : phone ? 2 : 3, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 15, height: 1.45, color: Color(0xFFD5D5DB))),
                      ],
                      SizedBox(height: low ? 12 : 22),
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
                // On a phone the dots sit below, clear of the buttons.
                Positioned(
                  right: widget.end,
                  bottom: low ? 20 : phone ? 6 : 66,
                  child: Row(children: [
                    for (var j = 0; j < widget.films.length; j++)
                      Semantics(container: true, button: true, selected: j == _i, label: tr('Picture {0} of {1}', [j + 1, widget.films.length]), child: GestureDetector(
                        onTap: () => _go(j),
                        behavior: HitTestBehavior.opaque,
                        // The ring of the picture on show closes while it is up.
                        child: Padding(
                          padding: const EdgeInsets.all(8),
                          child: j == _i ? _PhaseDot(key: ValueKey('$j ${film.id}'), run: !_moving) : const SeenRing(0, size: 12, check: false),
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

/// How high the big picture on Home is. Large text needs more of it.
double _spotlightHeight(BuildContext context) {
  final size = MediaQuery.sizeOf(context);
  final more = (context.textGrowth - 1).clamp(0.0, 1.0) * 160;
  if (context.low) return (size.height * 0.7).clamp(256.0, 460.0) + more;
  return (size.width < 700 ? (size.height * 0.68).clamp(420.0, 640.0) : (size.height * 0.8).clamp(460.0, 860.0)) + more;
}

/// The ring that closes while a picture is on show (8 seconds).
class _PhaseDot extends StatelessWidget {
  final bool run;
  const _PhaseDot({required this.run, super.key});

  @override
  Widget build(BuildContext context) => Device.lite || !run
      ? const SeenRing(1, size: 18, check: false)
      : TweenAnimationBuilder<double>(
          tween: Tween(begin: 0, end: 1),
          duration: const Duration(seconds: 8),
          builder: (_, v, _) => SeenRing((v * 48).round() / 48, size: 18, check: false),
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

/// TVs: the menu at the top, looking like the side menu on computers.
class _Sections extends StatelessWidget {
  final double pad;
  final int selected;
  final Set<int> hidden;
  final ValueChanged<int> onSelect;
  const _Sections({required this.pad, required this.selected, required this.onSelect, this.hidden = const {}});

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        padding: EdgeInsets.fromLTRB(pad, 2, pad, 2),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          for (final (i, (icon, label)) in _sectionIcons.indexed)
            if (i != _serverTab && !hidden.contains(i))
              Padding(
                padding: const EdgeInsets.only(right: 6),
                child: _SectionButton(icon: icon, label: label, selected: i == selected, onTap: () => onSelect(i)),
              ),
        ]),
      );
}

class _SectionButton extends StatefulWidget {
  final IconData icon;
  final String label;
  final bool selected;
  final VoidCallback onTap;
  const _SectionButton({required this.icon, required this.label, required this.selected, required this.onTap});

  @override
  State<_SectionButton> createState() => _SectionButtonState();
}

class _SectionButtonState extends State<_SectionButton> {
  // The remote's place: a white ring.
  bool _focus = false;

  @override
  Widget build(BuildContext context) {
    final on = widget.selected;
    final c = on || _focus ? Colors.white : const Color(0xB3FFFFFF);
    return Material(
      color: Colors.transparent,
      child: Semantics(container: true, button: true, selected: on, child: InkWell(
        onTap: widget.onTap,
        onFocusChange: (f) => setState(() => _focus = f),
        borderRadius: BorderRadius.circular(14),
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 200),
          constraints: const BoxConstraints(minWidth: 68),
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
          decoration: BoxDecoration(
            color: on ? const Color(0x2EFFFFFF) : (_focus ? const Color(0x1FFFFFFF) : Colors.transparent),
            borderRadius: BorderRadius.circular(14),
            border: Border.all(color: _focus ? Colors.white : Colors.transparent, width: 2.5),
          ),
          child: Column(mainAxisSize: MainAxisSize.min, children: [
            Icon(widget.icon, size: 24, color: c),
            const SizedBox(height: 2),
            Text(widget.label, style: TextStyle(fontSize: 12, height: 1.2, fontWeight: FontWeight.w600, color: c)),
          ]),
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
  final double end;
  const _ArrivedBanner({required this.request, required this.pad, required this.end, required this.onOpen, required this.onDismiss});

  @override
  Widget build(BuildContext context) => Padding(
        padding: EdgeInsets.fromLTRB(pad, 14, end, 0),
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

/// Only Admins have it; it opens the server's own page.
const _serverTab = 5;

/// Phones: the menu's items, an icon above a small name, with the white pill
/// that slides to the chosen one.
class _SlidingPill extends StatefulWidget {
  final int selected;
  final Set<int> hidden;
  final ValueChanged<int> onSelect;
  const _SlidingPill({required this.selected, required this.hidden, required this.onSelect});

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
    const h = 54.0;
    final at = _at;
    Widget item(int i, IconData icon, String label) {
      final on = i == widget.selected;
      // Before the first measuring the item brings its own white.
      final c = on ? Pal.black : (_hover == i ? Colors.white : Pal.soft);
      final face = Column(mainAxisAlignment: MainAxisAlignment.center, children: [
        Icon(icon, size: 22, color: c),
        const SizedBox(height: 2),
        // Smaller rather than cut off, on a narrow phone or with large text.
        Flexible(child: FittedBox(fit: BoxFit.scaleDown, child: Text(label, maxLines: 1, softWrap: false, style: TextStyle(fontSize: 10.5, fontWeight: FontWeight.w600, color: c)))),
      ]);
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
            padding: const EdgeInsets.symmetric(horizontal: 2),
            decoration: on && at == null ? BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(h / 2)) : null,
            child: face,
          ),
        ),
      );
      return Expanded(child: button);
    }

    return Material(
      color: Pal.float,
      elevation: 12,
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
              Row(children: [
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

/// Wide windows: a slim menu down the left, the logo on top and search,
/// Cast and the account at the bottom.
class _Rail extends StatelessWidget {
  static const width = 84.0;
  final int selected;
  final Set<int> hidden;
  final String name;
  final VoidCallback onSearch;
  final ValueChanged<int> onSelect;
  const _Rail({required this.selected, required this.hidden, required this.name, required this.onSearch, required this.onSelect});

  @override
  Widget build(BuildContext context) => Container(
        width: width,
        decoration: const FadeBox(
          gradient: SoftFade(colors: [Color(0xE608090D), Color(0x0008090D)]),
        ),
        child: SafeArea(
          right: false,
          // A phone on its side is lower than all of it: then it scrolls.
          child: LayoutBuilder(builder: (_, box) => SingleChildScrollView(child: ConstrainedBox(
              constraints: BoxConstraints(minHeight: box.maxHeight), child: IntrinsicHeight(child: Column(children: [
            const SizedBox(height: 18),
            const WaveLogo(size: 38),
            const SizedBox(height: 26),
            for (final (i, (icon, label)) in _sectionIcons.indexed)
              if (!hidden.contains(i)) _RailItem(icon: icon, label: label, on: i == selected, onTap: () => onSelect(i)),
            const Spacer(),
            IconButton(tooltip: tr('Search'), onPressed: onSearch, icon: const Icon(Icons.search_rounded, color: Colors.white70)),
            const CastButton(),
            const SizedBox(height: 4),
            _RailItem(icon: Icons.settings_rounded, label: tr('Settings'), on: false, onTap: () => SettingsPage.open(context)),
            const SizedBox(height: 8),
            _AccountButton(name: name),
            const SizedBox(height: 18),
          ]))))),
        ),
      );
}

class _RailItem extends StatefulWidget {
  final IconData icon;
  final String label;
  final bool on;
  final VoidCallback onTap;
  const _RailItem({required this.icon, required this.label, required this.on, required this.onTap});

  @override
  State<_RailItem> createState() => _RailItemState();
}

class _RailItemState extends State<_RailItem> {
  bool _hover = false;

  @override
  Widget build(BuildContext context) {
    final c = widget.on ? Colors.white : (_hover ? const Color(0xE6FFFFFF) : const Color(0x8CFFFFFF));
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        onEnter: (_) => setState(() => _hover = true),
        onExit: (_) => setState(() => _hover = false),
        child: Semantics(container: true, button: true, selected: widget.on, child: GestureDetector(
          onTap: widget.onTap,
          behavior: HitTestBehavior.opaque,
          child: AnimatedContainer(
            duration: const Duration(milliseconds: 200),
            width: 64,
            padding: const EdgeInsets.symmetric(vertical: 9),
            decoration: BoxDecoration(
              color: widget.on ? const Color(0x1FFFFFFF) : (_hover ? const Color(0x0FFFFFFF) : Colors.transparent),
              borderRadius: BorderRadius.circular(14),
            ),
            child: Column(children: [
              Icon(widget.icon, size: 24, color: c),
              const SizedBox(height: 4),
              // A long word in Swedish gets a little smaller, never two lines.
              FittedBox(
                fit: BoxFit.scaleDown,
                child: Text(widget.label, maxLines: 1, style: TextStyle(fontSize: 11, fontWeight: FontWeight.w600, color: c)),
              ),
            ]),
          ),
        )),
      ),
    );
  }
}

/// Phones: the menu along the bottom, within reach of a thumb.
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
          child: _SlidingPill(selected: selected, hidden: hidden, onSelect: onSelect),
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
            height: _spotlightHeight(context),
            padding: EdgeInsets.fromLTRB(pad, 0, 0, phone ? 30 : 64),
            decoration: const FadeBox(
              gradient: SoftFade(begin: Alignment.topCenter, end: Alignment.bottomCenter, colors: [Color(0x0FFFFFFF), Color(0x00FFFFFF)]),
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
