import 'package:material_ui/material_ui.dart';

import '../rust/api/palantiri.dart';
import '../session.dart';
import 'film_page.dart';
import 'player.dart';
import 'stone.dart';
import 'theme.dart';
import 'widgets.dart';

class HomePage extends StatefulWidget {
  const HomePage({super.key});

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  HomeView? _home;
  List<Film>? _all;
  String _sort = 'title';
  String? _error;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_home == null && _error == null) _load();
  }

  Future<void> _load() async {
    final s = SessionScope.of(context);
    try {
      final results = await Future.wait([s.home(), s.films(_sort)]);
      if (!mounted) return;
      setState(() {
        _home = results[0] as HomeView;
        _all = results[1] as List<Film>;
        _error = null;
      });
    } catch (e) {
      if (mounted) setState(() => _error = 'Could not reach your server.');
    }
  }

  Future<void> _open(Film f) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => FilmPage(film: f)));
    _load();
  }

  Future<void> _play(Film f) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => PlayerPage(film: f, resume: true)));
    _load();
  }

  @override
  Widget build(BuildContext context) {
    final session = SessionScope.of(context);
    final home = _home;
    final hero = home == null
        ? null
        : (home.continueWatching.isNotEmpty ? home.continueWatching.first : (home.recentlyAdded.isEmpty ? null : home.recentlyAdded.first));
    final width = MediaQuery.sizeOf(context).width;
    final pad = width > 900 ? 56.0 : 22.0;

    return Scaffold(
      body: Backdrop(
        child: RefreshIndicator(
          onRefresh: _load,
          color: Colors.black,
          backgroundColor: Colors.white,
          child: CustomScrollView(
            slivers: [
              SliverToBoxAdapter(child: _TopBar(name: session.user?.name ?? '', onSignOut: session.signOut, pad: pad)),
              if (_error != null)
                SliverFillRemaining(
                  hasScrollBody: false,
                  child: Center(
                    child: Column(mainAxisSize: MainAxisSize.min, children: [
                      Text(_error!, style: const TextStyle(color: Pal.quiet, fontSize: 16)),
                      const SizedBox(height: 16),
                      OutlinedButton(onPressed: _load, child: const Text('Try again')),
                    ]),
                  ),
                )
              else if (home == null)
                const SliverFillRemaining(child: Center(child: PalantirStone(size: 90)))
              else ...[
                if (hero != null) SliverToBoxAdapter(child: _Hero(film: hero, pad: pad, onPlay: () => _play(hero), onMore: () => _open(hero))),
                if (home.continueWatching.isNotEmpty)
                  _Row(
                    title: 'Continue watching',
                    pad: pad,
                    height: 300 * 9 / 16 + 12,
                    children: [
                      for (final (i, f) in home.continueWatching.indexed)
                        Reveal(index: i, child: ResumeCard(film: f, onTap: () => _play(f))),
                    ],
                  ),
                if (home.recentlyAdded.isNotEmpty)
                  _Row(
                    title: 'Recently added',
                    pad: pad,
                    height: 150 * 1.5 + 56,
                    children: [
                      for (final (i, f) in home.recentlyAdded.indexed)
                        Reveal(index: i, child: PosterCard(film: f, onTap: () => _open(f))),
                    ],
                  ),
                SliverToBoxAdapter(
                  child: Padding(
                    padding: EdgeInsets.fromLTRB(pad, 28, pad, 16),
                    child: Row(children: [
                      const Text('All films', style: TextStyle(fontSize: 22, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
                      const SizedBox(width: 12),
                      Text('${_all?.length ?? 0}', style: const TextStyle(color: Pal.quiet, fontSize: 16)),
                      const Spacer(),
                      SegmentedButton<String>(
                        showSelectedIcon: false,
                        style: SegmentedButton.styleFrom(
                          backgroundColor: Pal.glass,
                          selectedBackgroundColor: Colors.white,
                          selectedForegroundColor: Colors.black,
                          side: BorderSide.none,
                        ),
                        segments: const [
                          ButtonSegment(value: 'title', label: Text('A–Z')),
                          ButtonSegment(value: 'added', label: Text('New')),
                          ButtonSegment(value: 'year', label: Text('Year')),
                        ],
                        selected: {_sort},
                        onSelectionChanged: (v) {
                          setState(() => _sort = v.first);
                          _load();
                        },
                      ),
                    ]),
                  ),
                ),
                if ((_all ?? []).isEmpty)
                  SliverToBoxAdapter(
                    child: Padding(
                      padding: EdgeInsets.symmetric(horizontal: pad, vertical: 40),
                      child: const Text('No films yet. The server scans your Movies folder on start and every hour.',
                          style: TextStyle(color: Pal.quiet, fontSize: 15)),
                    ),
                  )
                else
                  SliverPadding(
                    padding: EdgeInsets.fromLTRB(pad, 0, pad, 48),
                    sliver: SliverGrid(
                      gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
                        maxCrossAxisExtent: 170,
                        mainAxisSpacing: 26,
                        crossAxisSpacing: 22,
                        childAspectRatio: 150 / (225 + 50),
                      ),
                      delegate: SliverChildBuilderDelegate(
                        (context, i) => Reveal(index: i % 12, child: PosterCard(film: _all![i], width: double.infinity, onTap: () => _open(_all![i]))),
                        childCount: _all!.length,
                      ),
                    ),
                  ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

class _TopBar extends StatelessWidget {
  final String name;
  final VoidCallback onSignOut;
  final double pad;
  const _TopBar({required this.name, required this.onSignOut, required this.pad});

  @override
  Widget build(BuildContext context) => SafeArea(
        bottom: false,
        child: Padding(
          padding: EdgeInsets.fromLTRB(pad, 14, pad, 6),
          child: Row(children: [
            const PalantirStone(size: 34, float: false),
            const SizedBox(width: 12),
            const Wordmark(size: 18),
            const Spacer(),
            PopupMenuButton<String>(
              tooltip: name,
              color: const Color(0xFF1A1A1F),
              shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(16)),
              onSelected: (_) => onSignOut(),
              itemBuilder: (_) => [const PopupMenuItem(value: 'out', child: Text('Sign out'))],
              child: CircleAvatar(
                radius: 19,
                backgroundColor: Pal.glassHigh,
                child: Text(name.isEmpty ? '?' : name[0].toUpperCase(), style: const TextStyle(fontWeight: FontWeight.w600, color: Colors.white)),
              ),
            ),
          ]),
        ),
      );
}

class _Hero extends StatelessWidget {
  final Film film;
  final double pad;
  final VoidCallback onPlay;
  final VoidCallback onMore;
  const _Hero({required this.film, required this.pad, required this.onPlay, required this.onMore});

  @override
  Widget build(BuildContext context) {
    final h = (MediaQuery.sizeOf(context).height * 0.52).clamp(320.0, 560.0);
    final resume = film.positionSecs > 0 && !film.watched;
    return Padding(
      padding: EdgeInsets.fromLTRB(pad, 10, pad, 8),
      child: ClipRRect(
        borderRadius: BorderRadius.circular(28),
        child: SizedBox(
          height: h,
          child: Stack(fit: StackFit.expand, children: [
            if (film.backdropUrl != null)
              Poster(film, wide: true, label: false)
            else ...[
              const ColoredBox(color: Color(0xFF0E0E12)),
              Positioned(right: h * 0.12, top: h * 0.08, child: PalantirStone(size: h * 0.7)),
            ],
            const DecoratedBox(
              decoration: BoxDecoration(
                gradient: LinearGradient(
                  begin: Alignment.centerLeft,
                  end: Alignment.centerRight,
                  colors: [Color(0xF2050506), Color(0x99050506), Colors.transparent],
                  stops: [0, 0.45, 0.85],
                ),
              ),
            ),
            const DecoratedBox(
              decoration: BoxDecoration(
                gradient: LinearGradient(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [Colors.transparent, Color(0xCC050506)],
                  stops: [0.55, 1],
                ),
              ),
            ),
            Positioned(
              left: 36,
              bottom: 36,
              right: 36,
              child: Reveal(
                index: 0,
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 560),
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Text(resume ? 'CONTINUE WATCHING' : 'NEW IN THE STONE',
                        style: const TextStyle(color: Pal.quiet, fontSize: 12.5, letterSpacing: 2.2, fontWeight: FontWeight.w600)),
                    const SizedBox(height: 10),
                    Text(film.title, style: const TextStyle(fontSize: 42, fontWeight: FontWeight.w700, letterSpacing: -1, height: 1.05)),
                    const SizedBox(height: 10),
                    Text(
                      [if (film.year != null) '${film.year}', if (film.runtimeMin != null) '${film.runtimeMin} min', if (film.genres != null) film.genres!]
                          .join('  ·  '),
                      style: const TextStyle(color: Pal.quiet, fontSize: 14.5),
                    ),
                    if (film.overview != null) ...[
                      const SizedBox(height: 12),
                      Text(film.overview!, maxLines: 3, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 15, height: 1.45, color: Color(0xFFD5D5DB))),
                    ],
                    const SizedBox(height: 22),
                    Row(children: [
                      FilledButton.icon(onPressed: onPlay, icon: const Icon(Icons.play_arrow_rounded, size: 26), label: Text(resume ? 'Resume' : 'Play')),
                      const SizedBox(width: 12),
                      OutlinedButton(onPressed: onMore, child: const Text('More')),
                    ]),
                  ]),
                ),
              ),
            ),
          ]),
        ),
      ),
    );
  }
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
            padding: EdgeInsets.fromLTRB(pad, 28, pad, 14),
            child: Text(title, style: const TextStyle(fontSize: 22, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
          ),
          SizedBox(
            height: height + 24,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              clipBehavior: Clip.none,
              padding: EdgeInsets.symmetric(horizontal: pad, vertical: 8),
              itemCount: children.length,
              separatorBuilder: (_, _) => const SizedBox(width: 20),
              itemBuilder: (_, i) => children[i],
            ),
          ),
        ]),
      );
}
