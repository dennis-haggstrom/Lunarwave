import 'dart:async';

import 'package:cached_network_image/cached_network_image.dart';
import 'package:material_ui/material_ui.dart';

import '../cast.dart';
import '../device.dart';
import '../rust/api/palantiri.dart';
import '../mine.dart';
import '../plain.dart';
import '../session.dart';
import 'downloads_ui.dart';
import 'film_page.dart' show CastCard;
import 'player.dart';
import 'stone.dart';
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
          child: Text(t, style: TextStyle(fontSize: Device.isTv ? 18 : 21, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
        );
    final w = Device.isTv ? 128.0 : 140.0;
    return SliverPadding(
      padding: EdgeInsets.fromLTRB(pad, 0, pad, 48),
      sliver: SliverToBoxAdapter(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          if (m.cast.isNotEmpty) ...[
            heading(tr('Cast')),
            SideRow(height: 170, pad: 0, gap: 16, itemCount: m.cast.length, itemBuilder: (_, i) => CastCard(person: m.cast[i])),
            const SizedBox(height: 28),
          ],
          if (m.similar.isNotEmpty) ...[
            heading(tr('More like this')),
            SideRow(
              height: w * 1.5 + 50,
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
      count(show.seasonCount, 'season'),
      tr('{0} episodes', [show.episodeCount]),
      if (show.rating != null && show.rating! > 0) '★ ${show.rating!.toStringAsFixed(1)}',
    ].join('   ·   ');
    final done = show.episodeCount > 0 ? show.watchedCount / show.episodeCount : 0.0;

    return Scaffold(
      body: Backdrop(
        child: Stack(fit: StackFit.expand, children: [
          if (show.backdropUrl != null)
            Positioned(
              top: 0,
              left: 0,
              right: 0,
              height: size.height * (Device.isTv ? 0.7 : 0.9),
              child: ShaderMask(
                shaderCallback: (r) => const LinearGradient(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [Colors.white, Colors.transparent],
                  stops: [0.4, 1],
                ).createShader(r),
                blendMode: BlendMode.dstIn,
                child: Opacity(opacity: Device.isTv ? 0.5 : 0.85, child: CachedNetworkImage(imageUrl: sized(show.backdropUrl!, screenImageWidth(context)), memCacheWidth: screenImageWidth(context), fit: BoxFit.cover)),
              ),
            ),
          // Text stays readable on bright pictures.
          if (show.backdropUrl != null && !Device.isTv)
            const Positioned.fill(
              child: IgnorePointer(
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    gradient: LinearGradient(
                      colors: [Color(0xCC060607), Color(0x55060607), Color(0x11060607)],
                      stops: [0, 0.55, 1],
                    ),
                  ),
                ),
              ),
            ),
          SafeArea(
            child: CustomScrollView(slivers: [
              SliverPadding(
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
                    SizedBox(height: Device.isTv ? (wide ? size.height * 0.14 : 20) : size.height * (wide ? 0.30 : 0.24)),
                    Reveal(
                      index: 0,
                      child: Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
                        if (wide && Device.isTv)
                          Padding(
                            padding: const EdgeInsets.only(right: 40),
                            child: SizedBox(
                              width: 210,
                              child: AspectRatio(
                                aspectRatio: 2 / 3,
                                child: Container(
                                  decoration: BoxDecoration(
                                    borderRadius: BorderRadius.circular(20),
                                    boxShadow: const [BoxShadow(color: Colors.black87, blurRadius: 40, offset: Offset(0, 20))],
                                  ),
                                  child: ClipRRect(
                                    borderRadius: BorderRadius.circular(20),
                                    child: show.posterUrl == null
                                        ? const ColoredBox(color: Color(0xFF1A1A1F))
                                        : netImage(show.posterUrl!, width: 360, fallback: const ColoredBox(color: Color(0xFF1A1A1F))),
                                  ),
                                ),
                              ),
                            ),
                          ),
                        Expanded(
                          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                            if (show.logoUrl != null)
                              TitleArt(
                                url: show.logoUrl!,
                                title: show.title,
                                maxWidth: wide ? 460 : 300,
                                height: wide ? 140 : 96,
                                style: TextStyle(fontSize: wide ? 48 : 32, fontWeight: FontWeight.w700, letterSpacing: -1.2, height: 1.05),
                              )
                            else
                              Text(show.title, style: TextStyle(fontSize: wide ? 48 : 32, fontWeight: FontWeight.w700, letterSpacing: -1.2, height: 1.05)),
                            const SizedBox(height: 12),
                            if (Device.isTv)
                              Wrap(spacing: 14, crossAxisAlignment: WrapCrossAlignment.center, children: [
                                if (show.certification != null) RatingBadge(show.certification!),
                                Text(facts, style: const TextStyle(color: Pal.quiet, fontSize: 15)),
                              ])
                            else
                              Wrap(spacing: 8, runSpacing: 6, children: [
                                for (final m in [
                                  if (show.year != null) '${show.year}',
                                  if (show.certification != null && show.certification!.isNotEmpty) show.certification!,
                                  count(show.seasonCount, 'season'),
                                  tr('{0} episodes', [show.episodeCount]),
                                  if (show.rating != null && show.rating! > 0) '★ ${show.rating!.toStringAsFixed(1)}',
                                ])
                                  Container(
                                    padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 3),
                                    decoration: BoxDecoration(color: const Color(0x26FFFFFF), borderRadius: BorderRadius.circular(6)),
                                    child: Text(m, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600, color: Color(0xFFE4E4EA))),
                                  ),
                              ]),
                            if (show.overview != null) ...[
                              const SizedBox(height: 14),
                              ConstrainedBox(
                                constraints: const BoxConstraints(maxWidth: 640),
                                child: Text(show.overview!, maxLines: 4, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 15.5, height: 1.5, color: Color(0xFFD5D5DB))),
                              ),
                            ],
                            const SizedBox(height: 18),
                            SizedBox(
                              width: 320,
                              child: Row(children: [
                                Expanded(
                                  child: ClipRRect(
                                    borderRadius: BorderRadius.circular(4),
                                    child: TweenAnimationBuilder<double>(
                                      tween: Tween(begin: 0, end: done),
                                      duration: const Duration(milliseconds: 900),
                                      curve: Curves.easeOutCubic,
                                      builder: (_, v, _) => LinearProgressIndicator(value: v, minHeight: 5, color: Colors.white, backgroundColor: const Color(0x26FFFFFF)),
                                    ),
                                  ),
                                ),
                                const SizedBox(width: 12),
                                Text(tr('{0} of {1} watched', [show.watchedCount, show.episodeCount]), style: const TextStyle(color: Pal.quiet, fontSize: 13)),
                              ]),
                            ),
                            const SizedBox(height: 22),
                            Wrap(crossAxisAlignment: WrapCrossAlignment.center, spacing: 12, runSpacing: 12, children: [
                              if (next != null)
                                FilledButton.icon(
                                  autofocus: true,
                                  onPressed: () => _play(next),
                                  icon: const Icon(Icons.play_arrow_rounded, size: 26),
                                  label: Text('${next.positionSecs > 0 ? tr('Resume') : tr('Play')} S${next.season} E${next.episode}'),
                                ),
                              OutlinedButton.icon(
                                onPressed: () async {
                                  await orSay(context, () => SessionScope.of(context).setShowWatched(show.id, show.watchedCount < show.episodeCount));
                                  if (mounted) _load();
                                },
                                icon: Icon(show.watchedCount == show.episodeCount ? Icons.check_circle_rounded : Icons.check_circle_outline_rounded),
                                label: Text(show.watchedCount == show.episodeCount ? tr('All watched') : tr('Mark all watched')),
                              ),
                              MyListButton(kind: 'show', id: show.id),
                              FollowButton(showId: show.id),
                              if (season != null)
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
                                onTap: () => setState(() => _season = s.season),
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
                const SliverFillRemaining(child: Center(child: PalantirStone(size: 80)))
              else if (season != null)
                SliverPadding(
                  padding: EdgeInsets.fromLTRB(pad, 0, pad, 40),
                  sliver: SliverList.separated(
                    itemCount: season.episodes.length,
                    separatorBuilder: (_, _) => const SizedBox(height: 14),
                    itemBuilder: (_, i) {
                      final e = season.episodes[i];
                      return Reveal(
                        key: ValueKey('${_season}_${e.id}'),
                        index: i,
                        child: _EpisodeRow(episode: e, isNext: next?.id == e.id, onPlay: () => _play(e), onToggle: () => _toggle(e), wide: wide),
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
  const _EpisodeRow({required this.episode, required this.isNext, required this.wide, required this.onPlay, required this.onToggle});

  @override
  Widget build(BuildContext context) {
    final e = episode;
    final total = e.durationSecs ?? ((e.runtimeMin ?? 0) * 60.0);
    final part = total > 0 ? (e.positionSecs / total).clamp(0.0, 1.0) : 0.0;
    final still = SizedBox(
      width: wide ? 260 : 150,
      child: AspectRatio(
        aspectRatio: 16 / 9,
        child: Stack(fit: StackFit.expand, children: [
          e.stillUrl == null
              ? const DecoratedBox(
                  decoration: BoxDecoration(gradient: LinearGradient(colors: [Color(0xFF26262C), Color(0xFF121216)])),
                  child: Icon(Icons.tv_rounded, color: Color(0x33FFFFFF), size: 30),
                )
              : netImage(e.stillUrl!, width: 480, fallback: const ColoredBox(color: Color(0xFF1A1A1F))),
          if (part > 0)
            Positioned(
              left: 10,
              right: 10,
              bottom: 8,
              child: ClipRRect(
                borderRadius: BorderRadius.circular(3),
                child: LinearProgressIndicator(value: part, minHeight: 4, color: Colors.white, backgroundColor: const Color(0x40FFFFFF)),
              ),
            ),
          if (e.watched)
            Positioned(
              top: 8,
              right: 8,
              child: CircleAvatar(radius: 11, backgroundColor: Colors.white, child: Icon(Icons.check_rounded, size: 15, color: Colors.black, semanticLabel: tr('Watched'))),
            ),
        ]),
      ),
    );
    return Lift(
      onTap: onPlay,
      radius: 16,
      child: Container(
        color: isNext ? Pal.glassHigh : Pal.glass,
        padding: const EdgeInsets.all(12),
        child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
          ClipRRect(borderRadius: BorderRadius.circular(14), child: still),
          const SizedBox(width: 18),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              const SizedBox(height: 4),
              Row(children: [
                Text('${e.episode}', style: const TextStyle(color: Pal.quiet, fontWeight: FontWeight.w600, fontSize: 15)),
                const SizedBox(width: 12),
                Expanded(
                  child: Text(e.title ?? tr('Episode {0}', [e.episode]), maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 16.5)),
                ),
                if (isNext)
                  Container(
                    margin: const EdgeInsets.only(left: 8),
                    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                    decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(20)),
                    child: Text(tr('Up next'), style: TextStyle(color: Colors.black, fontSize: 12, fontWeight: FontWeight.w600)),
                  ),
              ]),
              const SizedBox(height: 4),
              Text(
                [if (e.runtimeMin != null) '${e.runtimeMin} min', if (e.airDate != null) e.airDate!].join('  ·  '),
                style: const TextStyle(color: Pal.quiet, fontSize: 13),
              ),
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
            icon: Icon(e.watched ? Icons.check_circle_rounded : Icons.check_circle_outline_rounded, color: e.watched ? Colors.white : Pal.quiet),
          ),
        ]),
      ),
    );
  }
}
