import 'dart:async';
import 'dart:math' as math;

import 'package:cached_network_image/cached_network_image.dart';
import 'package:material_ui/material_ui.dart';

import '../cast.dart';
import '../device.dart';
import '../film_facts.dart';
import '../rust/api/palantiri.dart';
import '../mine.dart';
import '../plain.dart';
import '../session.dart';
import '../downloads.dart';
import 'downloads_ui.dart';
import 'film_page.dart' show CastCard;
import 'look_button.dart';
import 'player.dart';
import 'backdrop.dart';
import 'screen_scale.dart';
import 'season_picker.dart';
import 'wave.dart';
import 'theme.dart';
import 'widgets.dart';
import '../words.dart';

/// A show: its art, Play next, season pills and the episodes.
class ShowPage extends StatefulWidget {
  final ShowInfo show;
  const ShowPage({required this.show, super.key});

  @override
  State<ShowPage> createState() => _ShowPageState();
}

class _ShowPageState extends State<ShowPage> {
  @override
  void initState() {
    super.initState();
    WarmPlayer.warm();
  }

  @override
  void dispose() {
    _ahead?.cancel();
    _on.dispose();
    if (Device.isTv) WarmPlayer.unload();
    super.dispose();
  }

  Timer? _ahead;

  /// Opens the episode that Play starts in the background (see FilmPage).
  void _loadNext(int ms) {
    _ahead?.cancel();
    _ahead = Timer(Duration(milliseconds: ms), () {
      final e = _page?.nextUp;
      if (e != null && mounted && (ModalRoute.of(context)?.isCurrent ?? false)) WarmPlayer.load(SessionScope.read(context), Playable.episode(e));
    });
  }

  ShowPageView? _page;
  ShowMoreView? _more;
  int _season = -1;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_page == null) _load();
    if (_more == null) _loadMore();
    if (_seasonsToAsk == null) _loadSeasonsToAsk();
  }

  /// The seasons of this show, for asking for those that aren't here.
  ShowSeasonsView? _seasonsToAsk;

  Future<void> _loadSeasonsToAsk() async {
    final s = SessionScope.read(context);
    if (s.token == null) return;
    try {
      final r = await s.showSeasons(showId: widget.show.id);
      if (mounted) setState(() => _seasonsToAsk = r);
    } catch (_) {
      // An older server: no button.
    }
  }

  bool get _canAskSeasons => _seasonsToAsk?.seasons.any(canPick) ?? false;

  Future<void> _askSeasons(String title) async {
    final of = _seasonsToAsk!;
    final picked = await pickSeasons(context, title, of.seasons);
    if (picked == null || !mounted) return;
    final s = SessionScope.read(context);
    final bar = ScaffoldMessenger.of(context);
    await orSay(context, () async {
      final r = await s.requestSeasons(of.tmdbId, picked);
      bar.showSnackBar(SnackBar(
          content: Text(r.status == 'failed' ? r.error ?? tr('Couldn\u2019t send') : tr('Asked for. It shows up here when it has downloaded.'))));
    });
    await _loadSeasonsToAsk();
  }

  Future<void> _loadMore() async {
    final s = SessionScope.read(context);
    if (s.token == null) return;
    try {
      final m = await showMore(baseUrl: s.serverUrl, token: s.token!, id: widget.show.id);
      if (mounted) setState(() => _more = m);
    } catch (_) {}
  }

  /// Cast and "More like this" under the episodes.
  Widget _extras(double pad) {
    final m = _more;
    if (m == null || (m.cast.isEmpty && m.similar.isEmpty)) return const SliverToBoxAdapter(child: SizedBox.shrink());
    Widget heading(String t) => Padding(
          padding: const EdgeInsets.fromLTRB(0, 8, 0, 14),
          child: Text(t, style: TextStyle(fontFamily: 'Outfit', fontSize: Device.isTv ? 18 : 21, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
        );
    final w = Device.isTv ? 128.0 : 140.0;
    return SliverPadding(
      padding: EdgeInsets.fromLTRB(pad, 0, pad, 48),
      sliver: SliverToBoxAdapter(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          if (m.cast.isNotEmpty) ...[
            heading(tr('Cast')),
            SideRow(height: 104 + 66 * math.max(1, context.textGrowth), pad: 0, gap: 16, itemCount: m.cast.length, itemBuilder: (_, i) => CastCard(person: m.cast[i])),
            const SizedBox(height: 28),
          ],
          if (m.similar.isNotEmpty) ...[
            heading(tr('More like this')),
            SideRow(
              height: w * 1.5 + posterText(context),
              pad: 0,
              itemCount: m.similar.length,
              itemBuilder: (_, i) {
                final o = m.similar[i];
                return ShowCard(
                  show: o,
                  width: w,
                  onTap: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => ShowPage(show: o))),
                );
              },
            ),
          ],
        ]),
      ),
    );
  }

  /// The Dolby badges of the seasons looked at so far.
  final _badges = <int, SeasonBadges>{};

  void _pick(int season) {
    setState(() => _season = season);
    _loadBadges();
  }

  Future<void> _loadBadges() async {
    final s = SessionScope.read(context);
    final season = _season;
    if (s.token == null || _badges.containsKey(season)) return;
    final b = await FilmFacts.season(s, widget.show.id, season);
    if (mounted && b != null) setState(() => _badges[season] = b);
  }

  String? _error;
  Future<void> _load() async {
    try {
      final p = await SessionScope.of(context).show(widget.show.id);
      if (!mounted) return;
      _loadNext(_page == null ? 500 : 1500);
      setState(() {
        _error = null;
        _page = p;
        if (_season == -1 || !p.seasons.any((s) => s.season == _season)) {
          _season = p.nextUp?.season ?? (p.seasons.isEmpty ? 1 : p.seasons.first.season);
        }
      });
      unawaited(_loadBadges());
    } catch (e) {
      // With the episodes already here, an older list is better than none.
      if (mounted && _page == null) setState(() => _error = plain(e));
    }
  }

  Future<void> _play(EpisodeInfo e) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => PlayerPage(item: Playable.episode(e), resume: true)));
    _load();
  }

  Future<void> _toggle(EpisodeInfo e) async {
    await orSay(context, () => SessionScope.of(context).setWatchedFor(MediaKind.episode, e.id, !e.watched));
    if (mounted) _load();
  }

  Future<void> _toggleAll(ShowInfo show) async {
    await orSay(context, () => SessionScope.of(context).setShowWatched(show.id, show.watchedCount < show.episodeCount));
    if (mounted) _load();
  }

  static String _seasonName(int n) => n == 0 ? tr('Specials') : tr('Season {0}', [n]);

  String _playText(EpisodeInfo next) => '${next.positionSecs > 0 ? tr('Resume') : tr('Play')} S${next.season} E${next.episode}';

  /// Phones: Play across the page, the rest as round buttons (see FilmPage).
  List<Widget> _phoneButtons(ShowInfo show, EpisodeInfo? next, SeasonInfo? season) {
    const look = ButtonLook.round;
    final all = show.episodeCount > 0 && show.watchedCount >= show.episodeCount;
    final trailer = show.trailer;
    return [
      const SizedBox(height: 20),
      ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 460),
        child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          if (next != null) ...[
            FilledButton.icon(
              style: FilledButton.styleFrom(minimumSize: const Size(0, 54)),
              onPressed: () => _play(next),
              icon: const Icon(Icons.play_arrow_rounded, size: 26),
              label: Text(_playText(next)),
            ),
            const SizedBox(height: 16),
          ],
          Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
            MyListButton(kind: 'show', id: show.id, look: look),
            LookButton(
              look: look,
              on: all,
              icon: Icons.check_rounded,
              label: all ? tr('All watched') : tr('Mark all watched'),
              short: tr('Watched'),
              onPressed: () => _toggleAll(show),
            ),
            FollowButton(showId: show.id, look: look),
            ThumbButton(kind: 'show', id: show.id, look: look),
            LookButton(
              look: look,
              icon: Icons.more_horiz_rounded,
              label: tr('More'),
              onPressed: () {
                final missing = season == null || !Downloads.supported ? const <EpisodeInfo>[] : notHere(season.episodes);
                showMoreSheet(context, show.title, [
                  if (missing.isNotEmpty)
                    (Icons.download_rounded, tr('Download {0}', [_seasonName(season!.season)]), () => downloadEpisodes(context, missing, _seasonName(season.season))),
                  if (_canAskSeasons) (Icons.add_rounded, tr('Ask for more seasons'), () => _askSeasons(show.title)),
                  if (trailer != null) (Icons.smart_display_outlined, tr('Trailer'), () => openTrailer(context, trailer)),
                  (
                    Mine.instance.rating('show', show.id) == -1 ? Icons.thumb_down_rounded : Icons.thumb_down_outlined,
                    tr('Not for me'),
                    () => Mine.instance.rate(SessionScope.read(context), 'show', show.id, -1),
                  ),
                ]);
              },
            ),
          ]),
        ]),
      ),
    ];
  }

  /// The episode the remote is on (TV): what it is about shows under the row.
  final _on = ValueNotifier<EpisodeInfo?>(null);

  /// TVs: the show, its buttons, the seasons and the episodes side by side,
  /// all on the first screen. (One block, so moving in it never scrolls.)
  Widget _tvTop(ShowInfo show, ShowPageView? p, SeasonInfo? season, EpisodeInfo? next, List<String> facts, double pad) {
    const look = ButtonLook.tv;
    const cardW = 196.0;
    final text = MediaQuery.textScalerOf(context);
    final under = (7 + (text.scale(14) + text.scale(12.5)) * 1.35).ceilToDouble();
    final all = show.episodeCount > 0 && show.watchedCount >= show.episodeCount;
    const title = TextStyle(fontFamily: 'Outfit', fontSize: 34, fontWeight: FontWeight.w600, letterSpacing: -1.2, height: 1.05);
    final start = season == null ? 0 : math.max(0, season.episodes.indexWhere((e) => e.id == next?.id));
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Padding(
        padding: EdgeInsets.fromLTRB(pad, 34, pad, 0),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          if (show.logoUrl != null)
            TitleArt(url: show.logoUrl!, title: show.title, maxWidth: 340, height: 64, style: title)
          else
            Text(show.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: title),
          const SizedBox(height: 8),
          // The badges beside the facts are those of the episode the remote
          // is on. (Their room is there from the start, so nothing jumps.)
          SizedBox(
            height: math.max(26, text.scale(13) * 1.3 + 10),
            child: Row(children: [
              Flexible(
                child: Text([...facts, if (show.watchedCount > 0) tr('{0} of {1} watched', [show.watchedCount, show.episodeCount])].join('  ·  '),
                    maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w500, color: Color(0xFFD9D9E0))),
              ),
              const SizedBox(width: 14),
              ValueListenableBuilder(
                valueListenable: _on,
                builder: (_, e, _) => Row(mainAxisSize: MainAxisSize.min, spacing: 8, children: [
                  for (final b in [...?_badges[_season]?.all, ...?_badges[_season]?.episodes[(e ?? next)?.id]]) FormatBadge(b),
                ]),
              ),
            ]),
          ),
          if (show.overview != null) ...[
            const SizedBox(height: 8),
            ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 560),
              child: Text(show.overview!, maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 14, height: 1.45, color: Color(0xFFC8C8CF))),
            ),
          ],
          const SizedBox(height: 14),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            clipBehavior: Clip.none,
            child: Row(children: [
              if (next != null) ...[
                FilledButton.icon(
                  autofocus: true,
                  onPressed: () => _play(next),
                  icon: const Icon(Icons.play_arrow_rounded, size: 24),
                  label: Text(_playText(next)),
                ),
                const SizedBox(width: 10),
              ],
              for (final b in [
                MyListButton(kind: 'show', id: show.id, look: look),
                LookButton(look: look, on: all, icon: Icons.check_rounded, label: all ? tr('All watched') : tr('Mark all watched'), onPressed: () => _toggleAll(show)),
                FollowButton(showId: show.id, look: look),
                if (_canAskSeasons) LookButton(look: look, icon: Icons.add_rounded, label: tr('More seasons'), onPressed: () => _askSeasons(show.title)),
                if (show.trailer != null)
                  LookButton(look: look, icon: Icons.smart_display_outlined, label: tr('Trailer'), onPressed: () => openTrailer(context, show.trailer!)),
                ThumbButton(kind: 'show', id: show.id, look: look),
                ThumbButton(kind: 'show', id: show.id, look: look, up: false),
              ])
                Padding(padding: const EdgeInsets.only(right: 6), child: b),
            ]),
          ),
          const SizedBox(height: 16),
        ]),
      ),
      if (p != null)
        SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          clipBehavior: Clip.none,
          padding: EdgeInsets.symmetric(horizontal: pad),
          child: Row(children: [
            for (final s in p.seasons)
              Padding(
                padding: const EdgeInsets.only(right: 6),
                child: _Pill(label: _seasonName(s.season), selected: s.season == _season, onTap: () => _pick(s.season)),
              ),
          ]),
        ),
      const SizedBox(height: 4),
      if (season != null)
        SideRow(
          key: ValueKey('season$_season'),
          height: (cardW * 9 / 16).ceilToDouble() + under,
          pad: pad,
          gap: 14,
          itemWidth: cardW,
          start: start,
          itemCount: season.episodes.length,
          itemBuilder: (_, i) {
            final e = season.episodes[i];
            return _TvEpisode(episode: e, onPlay: () => _play(e), onToggle: () => _toggle(e), onFocus: () => _on.value = e);
          },
        ),
      if (season != null)
        // (Its room is there from the start, so nothing jumps.)
        Container(
          height: text.scale(13.5) * 1.4 * 2 + 4,
          padding: EdgeInsets.symmetric(horizontal: pad),
          constraints: const BoxConstraints(maxWidth: 820),
          child: ValueListenableBuilder(
            valueListenable: _on,
            builder: (_, e, _) => Text((e ?? next)?.overview ?? '', maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 13.5, height: 1.4, color: Pal.soft)),
          ),
        ),
      const SizedBox(height: 14),
    ]);
  }

  @override
  Widget build(BuildContext context) {
    final p = _page;
    final show = p?.show_ ?? widget.show;
    final size = MediaQuery.sizeOf(context);
    final wide = size.width > 820;
    final pad = wide ? 56.0 : 20.0;
    final next = p?.nextUp;
    final season = p?.seasons.where((s) => s.season == _season).firstOrNull;
    final facts = [
      if (show.year != null) '${show.year}',
      if (show.certification != null && show.certification!.isNotEmpty) show.certification!,
      count(show.seasonCount, 'season'),
      count(show.episodeCount, 'episode'),
      if (show.rating != null && show.rating! > 0) '★ ${show.rating!.toStringAsFixed(1)}',
    ];
    final tv = Device.isTv;
    final phone = !wide && !tv;
    final done = show.episodeCount > 0 ? show.watchedCount / show.episodeCount : 0.0;

    return Scaffold(
      body: Backdrop(
        child: Stack(fit: StackFit.expand, children: [
          if (show.backdropUrl != null)
            Positioned(
              top: 0,
              left: 0,
              right: 0,
              // (Whole pixels: a part of one stays outside the fade, as a line.)
              height: (size.height * (Device.isTv ? 0.7 : 0.9)).floorToDouble(),
              child: ShaderMask(
                shaderCallback: (r) => const SoftFade(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [Colors.white, Colors.transparent],
                  stops: [0.4, 1],
                ).createShader(r),
                blendMode: BlendMode.dstIn,
                child: Opacity(opacity: Device.isTv ? 0.5 : 0.85, child: WideArt(child: CachedNetworkImage(imageUrl: sized(show.backdropUrl!, screenImageWidth(context)), memCacheWidth: screenImageWidth(context), fit: BoxFit.cover))),
              ),
            ),
          if (!Device.isTv) ArtTint(show.backdropUrl ?? show.posterUrl),
          // Text stays readable on bright pictures.
          if (show.backdropUrl != null && !Device.isTv)
            const Positioned.fill(
              child: IgnorePointer(
                child: DecoratedBox(
                  decoration: FadeBox(
                    gradient: SoftFade(
                      colors: [Color(0xCC08090D), Color(0x5508090D), Color(0x1108090D)],
                      stops: [0, 0.55, 1],
                    ),
                  ),
                ),
              ),
            ),
          SafeArea(
            child: CustomScrollView(slivers: [
              if (tv) SliverToBoxAdapter(child: _tvTop(show, p, season, next, facts, pad))
              else SliverPadding(
                padding: EdgeInsets.fromLTRB(pad, 12, pad, 0),
                sliver: SliverToBoxAdapter(
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Row(children: [
                      IconButton.filledTonal(
                        tooltip: tr('Back'),
                        onPressed: () => Navigator.of(context).pop(),
                        style: IconButton.styleFrom(backgroundColor: Pal.glassHigh),
                        icon: const Icon(Icons.arrow_back_rounded, color: Colors.white),
                      ),
                      const Spacer(),
                      const CastButton(filled: true),
                    ]),
                    SizedBox(height: size.height * (context.low ? 0.02 : wide ? 0.30 : 0.24)),
                    Reveal(
                      index: 0,
                      child: Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
                        Expanded(
                          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                            if (show.logoUrl != null)
                              TitleArt(
                                url: show.logoUrl!,
                                title: show.title,
                                maxWidth: wide ? 460 : 300,
                                height: wide ? 140 : 96,
                                style: TextStyle(fontFamily: 'Outfit', fontSize: wide ? 48 : 32, fontWeight: FontWeight.w600, letterSpacing: -1.2, height: 1.05),
                              )
                            else
                              Text(show.title, style: TextStyle(fontFamily: 'Outfit', fontSize: wide ? 48 : 32, fontWeight: FontWeight.w600, letterSpacing: -1.2, height: 1.05)),
                            const SizedBox(height: 12),
                            if (phone) FactsLine(facts) else
                              Wrap(spacing: 8, runSpacing: 6, children: [
                                for (final m in facts)
                                  Container(
                                    padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 4),
                                    decoration: BoxDecoration(color: const Color(0x26FFFFFF), borderRadius: BorderRadius.circular(20)),
                                    child: Text(m, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600, color: Color(0xFFE4E4EA))),
                                  ),
                              ]),
                            FormatBadges(_badges[_season]?.all ?? const []),
                            if (phone) ..._phoneButtons(show, next, season),
                            if (show.overview != null) ...[
                              const SizedBox(height: 14),
                              ConstrainedBox(
                                constraints: const BoxConstraints(maxWidth: 640),
                                child: Text(show.overview!, maxLines: 4, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 15.5, height: 1.5, color: Color(0xFFD5D5DB))),
                              ),
                            ],
                            const SizedBox(height: 18),
                            Row(mainAxisSize: MainAxisSize.min, children: [
                              TweenAnimationBuilder<double>(
                                tween: Tween(begin: 0, end: done),
                                duration: const Duration(milliseconds: 900),
                                curve: Curves.easeOutCubic,
                                builder: (_, v, _) => ExcludeSemantics(child: SeenRing(v, size: 26)),
                              ),
                              const SizedBox(width: 12),
                              Text(tr('{0} of {1} watched', [show.watchedCount, show.episodeCount]), style: const TextStyle(color: Pal.soft, fontSize: 14.5, fontWeight: FontWeight.w500)),
                            ]),
                            if (!phone) const SizedBox(height: 22),
                            if (!phone) Wrap(crossAxisAlignment: WrapCrossAlignment.center, spacing: 12, runSpacing: 12, children: [
                              if (next != null)
                                FilledButton.icon(
                                  autofocus: true,
                                  onPressed: () => _play(next),
                                  icon: const Icon(Icons.play_arrow_rounded, size: 26),
                                  label: Text('${next.positionSecs > 0 ? tr('Resume') : tr('Play')} S${next.season} E${next.episode}'),
                                ),
                              OutlinedButton.icon(
                                onPressed: () => _toggleAll(show),
                                icon: Icon(show.watchedCount == show.episodeCount ? Icons.check_circle_rounded : Icons.check_circle_outline_rounded),
                                label: Text(show.watchedCount == show.episodeCount ? tr('All watched') : tr('Mark all watched')),
                              ),
                              MyListButton(kind: 'show', id: show.id),
                              FollowButton(showId: show.id),
                              if (_canAskSeasons)
                                OutlinedButton.icon(
                                  onPressed: () => _askSeasons(show.title),
                                  icon: const Icon(Icons.add_rounded),
                                  label: Text(tr('Ask for more seasons')),
                                ),
                              if (season != null && Downloads.supported)
                                SeasonDownloadButton(
                                    episodes: season.episodes, label: season.season == 0 ? tr('Specials') : tr('Season {0}', [season.season])),
                              if (show.trailer != null)
                                OutlinedButton.icon(
                                  onPressed: () => openTrailer(context, show.trailer!),
                                  icon: const Icon(Icons.smart_display_outlined),
                                  label: Text(tr('Trailer')),
                                ),
                              Thumbs(kind: 'show', id: show.id),
                            ]),
                          ]),
                        ),
                      ]),
                    ),
                    const SizedBox(height: 36),
                    if (p != null)
                      SingleChildScrollView(
                        scrollDirection: Axis.horizontal,
                        clipBehavior: Clip.none,
                        child: Row(children: [
                          for (final s in p.seasons)
                            Padding(
                              padding: const EdgeInsets.only(right: 10),
                              child: _Pill(
                                label: s.season == 0 ? tr('Specials') : tr('Season {0}', [s.season]),
                                selected: s.season == _season,
                                onTap: () => _pick(s.season),
                              ),
                            ),
                        ]),
                      ),
                    const SizedBox(height: 18),
                  ]),
                ),
              ),
              if (p == null && _error != null)
                SliverFillRemaining(
                  hasScrollBody: false,
                  child: Center(
                    child: Column(mainAxisSize: MainAxisSize.min, children: [
                      Padding(padding: const EdgeInsets.all(20), child: Text(_error!, textAlign: TextAlign.center, style: const TextStyle(color: Pal.quiet, fontSize: 15))),
                      FilledButton(
                        onPressed: () {
                          setState(() => _error = null);
                          _load();
                        },
                        child: Text(tr('Try again')),
                      ),
                    ]),
                  ),
                )
              else if (p == null)
                const SliverFillRemaining(child: WaveLoader())
              else if (season != null && !tv)
                SliverPadding(
                  padding: EdgeInsets.fromLTRB(pad, 0, pad, 40),
                  sliver: sliverRows(
                    context,
                    count: season.episodes.length,
                    gap: 14,
                    row: (i) {
                      final e = season.episodes[i];
                      return Reveal(
                        key: ValueKey('${_season}_${e.id}'),
                        index: i,
                        child: _EpisodeRow(episode: e, isNext: next?.id == e.id, onPlay: () => _play(e), onToggle: () => _toggle(e), wide: wide, badges: _badges[_season]?.episodes[e.id] ?? const []),
                      );
                    },
                  ),
                ),
              if (p != null) _extras(pad),
            ]),
          ),
        ]),
      ),
    );
  }
}

/// TVs: one episode in the row, its name and length under the picture.
class _TvEpisode extends StatelessWidget {
  final EpisodeInfo episode;
  final VoidCallback onPlay;
  final VoidCallback onToggle;
  final VoidCallback onFocus;
  const _TvEpisode({required this.episode, required this.onPlay, required this.onToggle, required this.onFocus});

  @override
  Widget build(BuildContext context) {
    final e = episode;
    final total = e.durationSecs ?? ((e.runtimeMin ?? 0) * 60.0);
    final part = e.positionSecs > 0 && total > 0 ? (e.positionSecs / total).clamp(0.0, 1.0) : (e.watched ? 1.0 : 0.0);
    final name = '${e.episode}. ${e.title ?? tr('Episode {0}', [e.episode])}';
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Focus(
        canRequestFocus: false,
        skipTraversal: true,
        onFocusChange: (has) => has ? onFocus() : null,
        child: HoldMenu(
          title: name,
          onTap: onPlay,
          actions: [
            (Icons.play_arrow_rounded, e.positionSecs > 0 ? tr('Resume') : tr('Play'), onPlay),
            (Icons.check_circle_outline_rounded, e.watched ? tr('Mark unwatched') : tr('Mark watched'), onToggle),
          ],
          child: Lift(
            onTap: onPlay,
            radius: 16,
            grow: 1.03,
            label: spoken(e),
            child: AspectRatio(
              aspectRatio: 16 / 9,
              child: Stack(fit: StackFit.expand, children: [
                Art(e.stillUrl, icon: Icons.tv_rounded),
                if (part > 0) SeenMark(part),
              ]),
            ),
          ),
        ),
      ),
      const SizedBox(height: 5),
      Padding(
        padding: const EdgeInsets.symmetric(horizontal: 4),
        child: ExcludeSemantics(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(name, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 14, height: 1.3, fontWeight: FontWeight.w600)),
            Text([if (e.runtimeMin != null) '${e.runtimeMin} min', ?e.airDate].join('  ·  '), maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 12.5, height: 1.3, color: Pal.quiet)),
          ]),
        ),
      ),
    ]);
  }
}

class _Pill extends StatelessWidget {
  final String label;
  final bool selected;
  final VoidCallback onTap;
  const _Pill({required this.label, required this.selected, required this.onTap});

  @override
  Widget build(BuildContext context) => Lift(
        onTap: onTap,
        radius: 40,
        label: label,
        selected: selected,
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 300),
          curve: Curves.easeOutCubic,
          padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 11),
          color: selected ? Colors.white : Pal.glass,
          child: Text(label, style: TextStyle(color: selected ? Colors.black : Colors.white, fontWeight: FontWeight.w600, fontSize: 14.5)),
        ),
      );
}

class _EpisodeRow extends StatelessWidget {
  final EpisodeInfo episode;
  final bool isNext;
  final bool wide;
  final VoidCallback onPlay;
  final VoidCallback onToggle;

  /// What this episode has and others of the season don't.
  final List<String> badges;
  const _EpisodeRow({required this.badges, required this.episode, required this.isNext, required this.wide, required this.onPlay, required this.onToggle});

  @override
  Widget build(BuildContext context) {
    final e = episode;
    final total = e.durationSecs ?? ((e.runtimeMin ?? 0) * 60.0);
    final part = total > 0 ? (e.positionSecs / total).clamp(0.0, 1.0) : 0.0;
    final still = SizedBox(
      width: wide ? 260 : (MediaQuery.sizeOf(context).width < 480 ? 120 : 150),
      child: AspectRatio(
        aspectRatio: 16 / 9,
        child: Stack(fit: StackFit.expand, children: [
          e.stillUrl == null
              ? const DecoratedBox(
                  decoration: FadeBox(gradient: SoftFade(colors: [Color(0xFF252A3C), Color(0xFF12141D)])),
                  child: Icon(Icons.tv_rounded, color: Color(0x33FFFFFF), size: 30),
                )
              : netImage(e.stillUrl!, width: 480, fallback: const ColoredBox(color: Color(0xFF161925))),
        ]),
      ),
    );
    const small = TextStyle(color: Pal.quiet, fontSize: 13);
    final minutes = e.runtimeMin == null ? null : '${e.runtimeMin} min';
    final upNext = Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
      decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(20)),
      child: Text(tr('Up next'), style: const TextStyle(color: Colors.black, fontSize: 12, fontWeight: FontWeight.w600)),
    );
    return Lift(
      onTap: onPlay,
      radius: 28,
      grow: 1.012,
      child: Container(
        color: isNext ? const Color(0xFF252A3C) : Pal.panel,
        padding: const EdgeInsets.all(10),
        child: Row(children: [
          ClipRRect(borderRadius: BorderRadius.circular(20), child: still),
          SizedBox(width: wide ? 18 : 14),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              const SizedBox(height: 4),
              // A phone: the title gets the whole line, two if it is long, and
              // Up next goes to the line below.
              if (!wide)
                Text.rich(
                  TextSpan(children: [
                    TextSpan(text: '${e.episode}  ', style: const TextStyle(color: Pal.quiet)),
                    TextSpan(text: e.title ?? tr('Episode {0}', [e.episode])),
                  ]),
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 16, height: 1.25),
                )
              else Row(children: [
                Text('${e.episode}', style: const TextStyle(color: Pal.quiet, fontWeight: FontWeight.w600, fontSize: 15)),
                const SizedBox(width: 12),
                Expanded(
                  child: Text(e.title ?? tr('Episode {0}', [e.episode]), maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 16.5)),
                ),
                if (isNext) Padding(padding: const EdgeInsets.only(left: 8), child: upNext),
              ]),
              const SizedBox(height: 4),
              if (wide)
                Text([?minutes, ?e.airDate, ...badges].join('  ·  '), style: small)
              else
                Wrap(spacing: 10, runSpacing: 4, crossAxisAlignment: WrapCrossAlignment.center, children: [
                  if (minutes != null) Text(minutes, style: small),
                  if (e.airDate != null) Text(e.airDate!, style: small),
                  for (final b in badges) Text(b, style: small),
                  if (isNext) upNext,
                ]),
              if (e.overview != null && wide) ...[
                const SizedBox(height: 8),
                Text(e.overview!, maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(color: Color(0xFFC8C8CF), fontSize: 14, height: 1.45)),
              ],
            ]),
          ),
          EpisodeDownloadIcon(episode: e),
          IconButton(
            tooltip: e.watched ? tr('Mark unwatched') : tr('Mark watched'),
            onPressed: onToggle,
            icon: SeenRing(e.watched && e.positionSecs <= 0 ? 1 : part, size: 26),
          ),
        ]),
      ),
    );
  }
}
