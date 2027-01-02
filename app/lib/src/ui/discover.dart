import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../device.dart';
import '../plain.dart';
import '../release.dart';
import '../rust/api/palantiri.dart';
import '../session.dart';
import 'coming_page.dart';
import 'season_picker.dart';
import 'theme.dart';
import 'widgets.dart';
import '../words.dart';
import 'screen_scale.dart';

/// Search, trending and requests: what Seerr did, inside the app.
/// Built as slivers so it sits in the home page's scroll view.
class DiscoverSection extends StatefulWidget {
  final double pad;

  /// Free at the right edge: less than [pad], which also clears the side menu.
  final double end;
  final void Function(bool isShow, int libraryId) onOpen;
  const DiscoverSection({required this.pad, required this.end, required this.onOpen, super.key});

  @override
  State<DiscoverSection> createState() => _DiscoverSectionState();
}

class _DiscoverSectionState extends State<DiscoverSection> {
  final _query = TextEditingController();
  Timer? _debounce;
  DiscoverView? _discover;
  List<RequestInfo> _requests = const [];
  /// Release dates of the requests, and what is coming.
  ReleaseCalendar? _calendar;
  List<FoundItem>? _results;
  bool _searching = false;
  String? _error, _searchError;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_discover == null && _error == null) _load();
  }

  @override
  void dispose() {
    _debounce?.cancel();
    _query.dispose();
    super.dispose();
  }

  void _openCalendar() {
    Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => ComingPage(calendar: _calendar!, onOpen: widget.onOpen)));
  }

  Future<void> _load() async {
    final s = SessionScope.of(context);
    // By itself: TMDB may take its time, and an older server has none.
    unawaited(ReleaseCalendar.load(s).then((c) {
      if (mounted) setState(() => _calendar = c);
    }, onError: (_) {}));
    try {
      final r = await Future.wait([s.discover(), s.requests()]);
      if (!mounted) return;
      setState(() {
        _discover = r[0] as DiscoverView;
        _requests = r[1] as List<RequestInfo>;
        _error = null;
      });
    } catch (e) {
      if (mounted) setState(() => _error = plain(e));
    }
  }

  void _onQuery(String q) {
    _debounce?.cancel();
    if (q.trim().isEmpty) {
      setState(() {
        _results = null;
        _searching = false;
      });
      return;
    }
    setState(() => _searching = true);
    _debounce = Timer(const Duration(milliseconds: 350), () => _search(q.trim()));
  }

  Future<void> _search(String q) async {
    try {
      final r = await SessionScope.of(context).search(q);
      if (!mounted || _query.text.trim() != q) return;
      setState(() {
        _results = r;
        _searching = false;
        _searchError = null;
      });
    } catch (e) {
      if (mounted && _query.text.trim() == q) {
        setState(() {
          _results = const [];
          _searching = false;
          _searchError = plain(e);
        });
      }
    }
  }

  Future<void> _openItem(FoundItem item) async {
    final changed = await showFoundSheet(context, item, canRequest: _canRequest(item), onOpen: widget.onOpen);
    if (changed == true) {
      await _load();
      if (_query.text.trim().isNotEmpty) await _search(_query.text.trim());
    }
  }

  Future<void> _openRequest(RequestInfo r) async {
    final changed = await showRequestSheet(context, r, notOut: _calendar?.notOut(r.isShow, r.tmdbId), onOpen: widget.onOpen);
    if (changed == true) _load();
  }

  bool _canRequest(FoundItem item) {
    final d = _discover;
    if (d == null) return true;
    return item.isShow ? d.canRequestShows : d.canRequestMovies;
  }

  @override
  Widget build(BuildContext context) {
    final pad = widget.pad;
    final d = _discover;
    final results = _results;
    final searching = _query.text.trim().isNotEmpty;
    final tv = Device.isTv;
    final rowHeight = tv ? _tvPoster * 1.5 + TvCardTitle.height(MediaQuery.textScalerOf(context)) - 8 : 150 * 1.5 + posterText(context) + 10;
    final field = TvField(
      controller: _query,
      onChanged: _onQuery,
      textInputAction: TextInputAction.search,
      style: TextStyle(fontSize: tv ? 14.5 : 16),
      decoration: InputDecoration(
        hintText: tr('Search for a film or show'),
        hintStyle: tv ? const TextStyle(fontSize: 14.5, color: Pal.quiet) : null,
        isDense: tv,
        prefixIcon: Icon(Icons.search_rounded, color: Pal.quiet, size: tv ? 20 : null),
        prefixIconConstraints: tv ? const BoxConstraints(minWidth: 44, minHeight: 40) : null,
        suffixIcon: searching && !tv
            ? IconButton(
                tooltip: tr('Clear'),
                icon: const Icon(Icons.close_rounded, color: Pal.quiet),
                onPressed: () {
                  _query.clear();
                  _onQuery('');
                },
              )
            : null,
        filled: true,
        fillColor: Pal.glass,
        constraints: tv ? const BoxConstraints(minHeight: 40, maxHeight: 40) : null,
        contentPadding: tv ? const EdgeInsets.only(top: 13, bottom: 9) : const EdgeInsets.symmetric(vertical: 16),
        border: OutlineInputBorder(borderRadius: BorderRadius.circular(999), borderSide: BorderSide.none),
      ),
    );

    return SliverMainAxisGroup(slivers: [
      // TVs: all on one line, so two whole rows of posters fit below.
      if (tv)
        SliverToBoxAdapter(
          child: Padding(
            padding: EdgeInsets.fromLTRB(pad, 6, widget.end, 0),
            child: Row(children: [
              Text(tr('Discover'), style: TextStyle(fontFamily: 'Outfit', fontSize: pageTitleSize(context), fontWeight: FontWeight.w600, letterSpacing: -0.3)),
              const Spacer(),
              SizedBox(width: 290, child: field),
              if (_calendar != null && !searching) ...[
                const SizedBox(width: 12),
                OutlinedButton.icon(
                  style: withFocusRing(OutlinedButton.styleFrom(
                    minimumSize: const Size(0, 40),
                    padding: const EdgeInsets.symmetric(horizontal: 16),
                    textStyle: const TextStyle(fontWeight: FontWeight.w600, fontSize: 14, fontFamily: 'Inter'),
                  )),
                  onPressed: _openCalendar,
                  icon: const Icon(Icons.calendar_month_rounded, size: 19),
                  label: Text(tr('Coming up')),
                ),
              ],
            ]),
          ),
        )
      else SliverToBoxAdapter(
        child: Padding(
          padding: EdgeInsets.fromLTRB(pad, context.low ? 0 : 22, widget.end, 6),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(tr('Discover'), style: TextStyle(fontFamily: 'Outfit', fontSize: pageTitleSize(context), fontWeight: FontWeight.w600, letterSpacing: -0.3)),
            const SizedBox(height: 4),
            Text(tr('Find any film or show. If it isn\u2019t here yet, ask for it and it will be fetched.'),
                style: TextStyle(color: Pal.quiet, fontSize: 14.5)),
            const SizedBox(height: 16),
            ConstrainedBox(constraints: const BoxConstraints(maxWidth: 620), child: field),
            if (_calendar != null && !searching) ...[
              const SizedBox(height: 14),
              OutlinedButton.icon(onPressed: _openCalendar, icon: const Icon(Icons.calendar_month_rounded), label: Text(tr('Coming up'))),
            ],
          ]),
        ),
      ),
      if (_error != null && d == null)
        SliverToBoxAdapter(
          child: Padding(
            padding: EdgeInsets.symmetric(horizontal: pad, vertical: 30),
            child: Text(_error!, style: const TextStyle(color: Pal.quiet, fontSize: 15)),
          ),
        )
      else if (searching) ...[
        if (_searching && results == null)
          const SliverToBoxAdapter(child: Padding(padding: EdgeInsets.all(40), child: Center(child: CircularProgressIndicator(color: Colors.white))))
        else if ((results ?? const []).isEmpty)
          SliverToBoxAdapter(
            child: Padding(
              padding: EdgeInsets.symmetric(horizontal: pad, vertical: 30),
              child: Text(_searchError ?? tr('Nothing found.'), style: const TextStyle(color: Pal.quiet, fontSize: 15)),
            ),
          )
        else if (results != null)
          SliverPadding(
            padding: EdgeInsets.fromLTRB(pad, 16, widget.end, 48),
            sliver: SliverLayoutBuilder(builder: (context, box) => SliverGrid(
              gridDelegate: tv
                  ? tvGrid(box.crossAxisExtent, MediaQuery.textScalerOf(context))
                  : posterGrid(box.crossAxisExtent, largest: 170, text: posterText(context), three: context.narrow && context.textGrowth < 1.4 && !SessionScope.of(context).bigPosters),
              delegate: SliverChildBuilderDelegate(
                (context, i) => Reveal(
                  index: i % 12,
                  child: FoundCard(item: results[i], width: double.infinity, onTap: () => _openItem(results[i])),
                ),
                childCount: results.length,
              ),
            )),
          ),
      ] else if (d == null)
        const SliverToBoxAdapter(child: Padding(padding: EdgeInsets.all(40), child: Center(child: CircularProgressIndicator(color: Colors.white))))
      else ...[
        if (_requests.isNotEmpty)
          _HRow(
            title: tr('Requests'),
            pad: pad,
            height: rowHeight,
            children: [
              for (final (i, r) in _requests.indexed) Reveal(index: i, child: RequestCard(request: r, notOut: _calendar?.notOut(r.isShow, r.tmdbId), onTap: () => _openRequest(r))),
            ],
          ),
        // Each row keeps loading (20 at a time) as it is scrolled.
        for (final (name, title, first) in [
          ('trending', tr('Trending this week'), d.trending),
          ('upcoming', tr('Coming soon'), const <FoundItem>[]),
          ('popular_movies', tr('Popular films'), d.popularMovies),
          ('now_playing', tr('In cinemas now'), const <FoundItem>[]),
          ('popular_shows', tr('Popular shows'), d.popularShows),
          ('on_the_air', tr('New episodes this week'), const <FoundItem>[]),
          ('top_movies', tr('Best rated films'), const <FoundItem>[]),
          ('top_shows', tr('Best rated shows'), const <FoundItem>[]),
        ])
          _PagedRow(
            key: ValueKey(name),
            name: name,
            title: title,
            first: first,
            pad: pad,
            height: rowHeight,
            onTap: _openItem,
          ),
        const SliverToBoxAdapter(child: SizedBox(height: 48)),
      ],
    ]);
  }
}

/// Posters on TVs: small enough for two whole rows on the screen.
const _tvPoster = 90.0;
double get _cardWidth => Device.isTv ? _tvPoster : 150;

/// The heading of a row.
Widget _rowTitle(String title, double pad) => Padding(
      padding: Device.isTv ? EdgeInsets.fromLTRB(pad, 6, pad, 0) : EdgeInsets.fromLTRB(pad, 28, pad, 14),
      child: Text(title, style: TextStyle(fontFamily: 'Outfit', fontSize: Device.isTv ? 16 : 20, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
    );

String statusLabel(String status, bool isShow) => switch (status) {
      'available' => tr('Here'),
      'sent' => tr('Requested'),
      'downloading' => tr('Downloading'),
      // It is here; its sound and subtitles are being checked.
      'preparing' => tr('Getting ready'),
      'failed' => tr('Couldn\u2019t send'),
      _ => isShow ? tr('Waiting for Sonarr') : tr('Waiting for Radarr'),
    };

IconData statusIcon(String status) => switch (status) {
      'available' => Icons.check_rounded,
      'failed' => Icons.priority_high_rounded,
      'downloading' => Icons.downloading_rounded,
      'preparing' => Icons.auto_fix_high_rounded,
      _ => Icons.schedule_rounded,
    };

class _Badge extends StatelessWidget {
  final IconData icon;
  final bool warn;
  const _Badge(this.icon, {this.warn = false});

  @override
  Widget build(BuildContext context) => CircleAvatar(
        radius: 12,
        backgroundColor: warn ? Pal.amber : Colors.white,
        child: Icon(icon, size: 16, color: warn ? Colors.white : Colors.black),
      );
}

/// A poster from search or discover, marked when it is in the library
/// or already asked for.
class FoundCard extends StatelessWidget {
  final FoundItem item;
  final VoidCallback onTap;
  /// Without one it is as wide as the cards of a row.
  final double? width;
  const FoundCard({required this.item, required this.onTap, this.width, super.key});

  @override
  Widget build(BuildContext context) {
    final status = item.libraryId != null ? 'available' : item.requestStatus;
    return SizedBox(
      width: width ?? _cardWidth,
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        AspectRatio(
          aspectRatio: 2 / 3,
          child: Lift(
            onTap: onTap,
            label: [item.title, tr(item.isShow ? 'show' : 'film'), if (item.year != null) '${item.year}', if (status != null) statusLabel(status, item.isShow)].join(', '),
            child: Stack(fit: StackFit.expand, children: [
              Art(item.posterUrl, label: item.posterUrl == null && !Device.isTv ? item.title : null, icon: item.isShow ? Icons.tv_rounded : Icons.movie_outlined),
              if (status != null) Positioned(top: 8, right: 8, child: _Badge(statusIcon(status), warn: status == 'failed')),
            ]),
          ),
        ),
        // The card itself says all this.
        if (Device.isTv) TvCardTitle(item.title) else ExcludeSemantics(child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        const SizedBox(height: 10),
        Text(item.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w500, fontSize: 14)),
        Text(
          [item.isShow ? tr('Show') : tr('Film'), if (item.year != null) '${item.year}'].join(' \u00b7 '),
          style: const TextStyle(color: Pal.quiet, fontSize: 12.5),
        ),
        ])),
      ]),
    );
  }
}

class RequestCard extends StatelessWidget {
  final RequestInfo request;
  /// "Not out yet, digital release 14 March".
  final String? notOut;
  final VoidCallback onTap;
  const RequestCard({required this.request, required this.onTap, this.notOut, super.key});

  bool get _waits => notOut != null && (request.status == 'sent' || request.status == 'requested');

  @override
  Widget build(BuildContext context) {
    final r = request;
    return SizedBox(
      width: _cardWidth,
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        AspectRatio(
          aspectRatio: 2 / 3,
          child: Lift(
            onTap: onTap,
            label: [r.title, tr(r.isShow ? 'show' : 'film'), statusLabel(r.status, r.isShow), if (_waits) notOut!, if (!r.mine) tr('asked for by {0}', [r.requestedBy])].join(', '),
            child: Stack(fit: StackFit.expand, children: [
              Art(r.posterUrl, label: r.posterUrl == null && !Device.isTv ? r.title : null, icon: r.isShow ? Icons.tv_rounded : Icons.movie_outlined),
              Positioned(top: 8, right: 8, child: _Badge(statusIcon(r.status), warn: r.status == 'failed')),
            ]),
          ),
        ),
        // The card itself says all this.
        if (Device.isTv) TvCardTitle(r.title) else ExcludeSemantics(child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        const SizedBox(height: 10),
        Text(r.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w500, fontSize: 14)),
        Text(
          _waits ? notOut! : r.mine ? statusLabel(r.status, r.isShow) : '${statusLabel(r.status, r.isShow)} \u00b7 ${r.requestedBy}',
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(color: r.status == 'failed' ? Pal.amber : Pal.quiet, fontSize: 12.5),
        ),
        ])),
      ]),
    );
  }
}

/// A Discover row that asks the server for the next 20 as it nears the end.
class _PagedRow extends StatefulWidget {
  final String name;
  final String title;
  final List<FoundItem> first;
  final double pad;
  final double height;
  final void Function(FoundItem) onTap;
  const _PagedRow({required this.name, required this.title, required this.first, required this.pad, required this.height, required this.onTap, super.key});

  @override
  State<_PagedRow> createState() => _PagedRowState();
}

class _PagedRowState extends State<_PagedRow> {
  late List<FoundItem> _items = [...widget.first];
  late int _page = widget.first.isEmpty ? 0 : 1;
  bool _loading = false;
  bool _end = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_items.isEmpty && !_loading && !_end) _more();
  }

  Future<void> _more() async {
    if (_loading || _end || _page >= 25) return;
    _loading = true;
    try {
      final next = await SessionScope.of(context).discoverRow(widget.name, _page + 1);
      if (!mounted) return;
      // TMDB pages overlap a little when the order changes between asks.
      final have = {for (final f in _items) '${f.isShow}${f.tmdbId}'};
      setState(() {
        _page++;
        _items = [..._items, ...next.where((f) => have.add('${f.isShow}${f.tmdbId}'))];
        if (next.isEmpty) _end = true;
      });
    } catch (_) {
      // Not the end: it asks again when the row moves.
    } finally {
      _loading = false;
    }
  }

  @override
  Widget build(BuildContext context) {
    if (_items.isEmpty) return const SliverToBoxAdapter(child: SizedBox.shrink());
    return SliverToBoxAdapter(
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        _rowTitle(widget.title, widget.pad),
        SideRow(
          height: widget.height,
          pad: widget.pad,
          itemCount: _items.length,
          itemBuilder: (_, i) {
            if (i >= _items.length - 8 && !_loading && !_end) {
              WidgetsBinding.instance.addPostFrameCallback((_) => _more());
            }
            final f = _items[i];
            return Reveal(index: i < 12 ? i : 0, child: FoundCard(item: f, onTap: () => widget.onTap(f)));
          },
        ),
      ]),
    );
  }
}

class _HRow extends StatelessWidget {
  final String title;
  final double pad;
  final double height;
  final List<Widget> children;
  const _HRow({required this.title, required this.pad, required this.height, required this.children});

  @override
  Widget build(BuildContext context) => SliverToBoxAdapter(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          _rowTitle(title, pad),
          SideRow(height: height, pad: pad, itemCount: children.length, itemBuilder: (_, i) => children[i]),
        ]),
      );
}

/// The big card for one film or show, with the Request button.
/// Returns true when something changed (a request was made).
Future<bool?> showFoundSheet(
  BuildContext context,
  FoundItem item, {
  required bool canRequest,
  required void Function(bool isShow, int libraryId) onOpen,
}) =>
    showGeneralDialog<bool>(
      context: context,
      barrierDismissible: true,
      barrierLabel: tr('Close'),
      barrierColor: const Color(0xB3000000),
      transitionDuration: const Duration(milliseconds: 280),
      transitionBuilder: (_, a, _, child) {
        final t = CurvedAnimation(parent: a, curve: Curves.easeOutCubic);
        return FadeTransition(opacity: t, child: ScaleTransition(scale: Tween(begin: 0.96, end: 1.0).animate(t), child: child));
      },
      pageBuilder: (ctx, _, _) => _FoundSheet(item: item, canRequest: canRequest, onOpen: onOpen),
    );

class _FoundSheet extends StatefulWidget {
  final FoundItem item;
  final bool canRequest;
  final void Function(bool isShow, int libraryId) onOpen;
  const _FoundSheet({required this.item, required this.canRequest, required this.onOpen});

  @override
  State<_FoundSheet> createState() => _FoundSheetState();
}

class _FoundSheetState extends State<_FoundSheet> {
  bool _busy = false;
  Future<void>? _loading;
  String? _status;
  String? _error;

  @override
  void initState() {
    super.initState();
    _status = widget.item.requestStatus;
    _loading = _loadSeasons();
    if (widget.item.libraryId == null) {
      notOutYet(SessionScope.read(context), isShow: widget.item.isShow, tmdbId: widget.item.tmdbId).then((n) {
        if (mounted && n != null) setState(() => _notOut = n);
      }, onError: (_) {});
    }
  }

  String? _notOut;

  /// A show's seasons; empty with an older server, or when none are known.
  List<SeasonChoice> _seasons = const [];
  bool _asked = false;

  Future<void> _loadSeasons() async {
    if (!widget.item.isShow || !widget.canRequest) return;
    try {
      final r = await SessionScope.read(context).showSeasons(tmdbId: widget.item.tmdbId);
      if (mounted) setState(() => _seasons = r.seasons);
    } catch (_) {
      // The plain Request button asks for the whole show.
    }
  }

  /// More of a show that is here or asked for already.
  bool get _more => (widget.item.libraryId != null || (_status != null && _status != 'failed')) && _seasons.any(canPick);

  Future<void> _request() async {
    List<int>? seasons;
    final more = _more;
    setState(() {
      _busy = true;
      _error = null;
    });
    // One may press before the list is here.
    await _loading;
    if (!mounted) return;
    // With one season there is nothing to choose.
    if (_seasons.where(canPick).length > 1 || (more && _seasons.any(canPick))) {
      seasons = await pickSeasons(context, widget.item.title, _seasons);
      if (!mounted) return;
      if (seasons == null) {
        setState(() => _busy = false);
        return;
      }
    }
    try {
      final r = await SessionScope.of(context).request(widget.item, seasons: seasons);
      if (!mounted) return;
      _asked = true;
      await _loadSeasons();
      if (!mounted) return;
      setState(() {
        _busy = false;
        _status = r.status;
        _error = r.status == 'failed' ? r.error : null;
      });
    } catch (e) {
      if (mounted) {
        setState(() {
          _busy = false;
          _error = plain(e);
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final item = widget.item;
    final size = MediaQuery.sizeOf(context);
    final wide = size.width > 720;
    final inLibrary = item.libraryId != null;
    final changed = _status != item.requestStatus || _asked;
    final facts = [
      item.isShow ? tr('Show') : tr('Film'),
      if (item.year != null) '${item.year}',
      if (item.rating != null) '\u2605 ${item.rating!.toStringAsFixed(1)}',
    ].join('  \u00b7  ');

    Widget action;
    if (inLibrary) {
      action = FilledButton.icon(
        onPressed: () {
          Navigator.of(context).pop(changed);
          widget.onOpen(item.isShow, item.libraryId!);
        },
        icon: const Icon(Icons.play_arrow_rounded),
        label: Text(tr('In your library')),
      );
    } else if (_more) {
      // Below it says what is on its way already.
      action = FilledButton.icon(
        onPressed: _busy ? null : _request,
        icon: const Icon(Icons.add_rounded),
        label: Text(tr('Ask for more seasons')),
      );
    } else if (_status == null || _status == 'failed') {
      action = FilledButton.icon(
        onPressed: _busy || !widget.canRequest ? null : _request,
        icon: _busy
            ? const SizedBox(width: 18, height: 18, child: CircularProgressIndicator(strokeWidth: 2, color: Colors.black))
            : Icon(_status == 'failed' ? Icons.refresh_rounded : Icons.add_rounded),
        label: Text(_status == 'failed' ? tr('Try again') : tr('Request')),
      );
    } else {
      action = FilledButton.tonalIcon(
        onPressed: null,
        icon: Icon(statusIcon(_status!)),
        label: Text(statusLabel(_status!, item.isShow)),
      );
    }

    final body = Padding(
      padding: const EdgeInsets.fromLTRB(26, 0, 26, 26),
      child: Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
        if (wide) ...[
          ClipRRect(
            borderRadius: BorderRadius.circular(16),
            child: SizedBox(width: 150, height: 225, child: Art(item.posterUrl, icon: item.isShow ? Icons.tv_rounded : Icons.movie_outlined)),
          ),
          const SizedBox(width: 24),
        ],
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
            Text(item.title, style: const TextStyle(fontFamily: 'Outfit', fontSize: 28, fontWeight: FontWeight.w600, letterSpacing: -0.6, height: 1.1)),
            const SizedBox(height: 8),
            Text(facts, style: const TextStyle(color: Pal.quiet, fontSize: 14)),
            if (_notOut != null) ...[
              const SizedBox(height: 8),
              Text(_notOut!, style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w500)),
            ],
            if (item.overview != null) ...[
              const SizedBox(height: 14),
              Text(item.overview!, maxLines: 6, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 14.5, height: 1.45)),
            ],
            const SizedBox(height: 20),
            if (inLibrary && _more)
              Wrap(spacing: 10, runSpacing: 10, children: [
                action,
                OutlinedButton.icon(onPressed: _busy ? null : _request, icon: const Icon(Icons.add_rounded), label: Text(tr('Ask for more seasons'))),
              ])
            else
              action,
            if (!inLibrary && !widget.canRequest && _status == null) ...[
              const SizedBox(height: 10),
              Text(item.isShow ? tr('Sonarr isn\u2019t set up on the server yet.') : tr('Radarr isn\u2019t set up on the server yet.'),
                  style: const TextStyle(color: Pal.quiet, fontSize: 13)),
            ],
            if (_status == 'sent' && _asked && _error == null) ...[
              const SizedBox(height: 10),
              Text(item.isShow ? tr('Sonarr is looking for it. You\u2019ll see it here when it arrives.') : tr('Radarr is looking for it. You\u2019ll see it here when it arrives.'),
                  style: const TextStyle(color: Pal.quiet, fontSize: 13)),
            ],
            if (_error != null) ...[
              const SizedBox(height: 10),
              Text(_error!, style: const TextStyle(color: Pal.amber, fontSize: 13)),
            ],
          ]),
        ),
      ]),
    );

    return SafeArea(
      child: Center(
        child: ConstrainedBox(
          constraints: BoxConstraints(maxWidth: 820, maxHeight: size.height * 0.9),
          child: Material(
            color: const Color(0xFF111114),
            clipBehavior: Clip.antiAlias,
            shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
            child: SingleChildScrollView(
              child: Stack(children: [
                SizedBox(
                  height: wide ? 300 : 220,
                  width: double.infinity,
                  child: Stack(fit: StackFit.expand, children: [
                    Art(item.backdropUrl ?? item.posterUrl),
                    const DecoratedBox(
                      decoration: FadeBox(
                        gradient: SoftFade(
                          begin: Alignment.topCenter,
                          end: Alignment.bottomCenter,
                          colors: [Color(0x00111114), Color(0xFF111114)],
                          stops: [0.2, 1],
                        ),
                      ),
                    ),
                  ]),
                ),
                Column(children: [
                  SizedBox(height: wide ? 170 : 150),
                  body,
                ]),
                Positioned(
                  top: 12,
                  right: 12,
                  child: IconButton.filledTonal(
                    tooltip: tr('Close'),
                    onPressed: () => Navigator.of(context).pop(changed),
                    icon: const Icon(Icons.close_rounded),
                  ),
                ),
              ]),
            ),
          ),
        ),
      ),
    );
  }
}

/// One request: its state, and Remove / Try again / Open.
Future<bool?> showRequestSheet(
  BuildContext context,
  RequestInfo r, {
  String? notOut,
  required void Function(bool isShow, int libraryId) onOpen,
}) {
  final session = SessionScope.of(context);
  final admin = session.user?.isAdmin ?? false;
  return showModalBottomSheet<bool>(
    context: context,
    backgroundColor: const Color(0xFF141418),
    shape: const RoundedRectangleBorder(borderRadius: BorderRadius.vertical(top: Radius.circular(28))),
    builder: (ctx) => SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(24, 22, 24, 18),
        child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
          Row(children: [
            ClipRRect(
              borderRadius: BorderRadius.circular(12),
              child: SizedBox(width: 64, height: 96, child: Art(r.posterUrl, icon: r.isShow ? Icons.tv_rounded : Icons.movie_outlined)),
            ),
            const SizedBox(width: 18),
            Expanded(
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(r.title, style: const TextStyle(fontFamily: 'Outfit', fontSize: 20, fontWeight: FontWeight.w600)),
                const SizedBox(height: 4),
                Text(tr('{0}  \u00b7  asked for by {1}', [statusLabel(r.status, r.isShow), r.mine ? tr('you') : r.requestedBy]),
                    style: TextStyle(color: r.status == 'failed' ? Pal.amber : Pal.quiet, fontSize: 14)),
                if (r.seasons != null) ...[
                  const SizedBox(height: 6),
                  Text(tr('Seasons: {0}', [r.seasons!.replaceAll(',', ', ')]), style: const TextStyle(fontSize: 14)),
                ],
                if (notOut != null && r.status != 'downloading') ...[
                  const SizedBox(height: 6),
                  Text(notOut, style: const TextStyle(fontSize: 14)),
                ],
                if (r.error != null && r.status == 'failed') ...[
                  const SizedBox(height: 6),
                  Text(r.error!, style: const TextStyle(color: Pal.quiet, fontSize: 12.5)),
                ],
              ]),
            ),
          ]),
          const SizedBox(height: 20),
          Wrap(spacing: 10, runSpacing: 10, children: [
            if (r.libraryId != null)
              FilledButton.icon(
                onPressed: () {
                  Navigator.of(ctx).pop(false);
                  onOpen(r.isShow, r.libraryId!);
                },
                icon: const Icon(Icons.play_arrow_rounded),
                label: Text(tr('Open')),
              ),
            if (r.status == 'failed' && admin)
              FilledButton.icon(
                onPressed: () async {
                  await orSay(ctx, () => session.retryRequest(r.id));
                  if (ctx.mounted) Navigator.of(ctx).pop(true);
                },
                icon: const Icon(Icons.refresh_rounded),
                label: Text(tr('Try again')),
              ),
            if (r.mine || admin)
              OutlinedButton.icon(
                onPressed: () async {
                  await orSay(ctx, () => session.removeRequest(r.id));
                  if (ctx.mounted) Navigator.of(ctx).pop(true);
                },
                icon: const Icon(Icons.delete_outline_rounded),
                label: Text(r.status == 'available' ? tr('Remove from list') : tr('Cancel request')),
              ),
          ]),
          if ((r.status == 'sent' || r.status == 'downloading') && (r.mine || admin)) ...[
            const SizedBox(height: 10),
            Text(
              r.isShow ? tr('Cancelling only takes it off this list. Sonarr keeps looking.') : tr('Cancelling only takes it off this list. Radarr keeps looking.'),
              style: const TextStyle(color: Pal.faint, fontSize: 12.5),
            ),
          ],
        ]),
      ),
    ),
  );
}
