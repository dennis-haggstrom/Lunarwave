import 'package:material_ui/material_ui.dart';

import '../cast.dart';
import '../device.dart';

import '../rust/api/palantiri.dart';
import '../session.dart';
import 'collection_page.dart';
import '../downloads.dart';
import 'downloads_ui.dart';
import 'player.dart';
import 'stone.dart';
import 'theme.dart';
import 'widgets.dart';

class FilmPage extends StatefulWidget {
  final Film film;
  /// The poster that was tapped flies here (see PosterCard.hero).
  final String? hero;
  const FilmPage({required this.film, this.hero, super.key});

  @override
  State<FilmPage> createState() => _FilmPageState();
}

class _FilmPageState extends State<FilmPage> {
  late Film _film = widget.film;
  FilmMoreView? _more;
  /// How far the page has scrolled: the backdrop darkens as the chapters,
  /// cast and "more like this" come up over it.
  final _scroll = ScrollController();
  final _dim = ValueNotifier(0.0);

  @override
  void initState() {
    super.initState();
    _scroll.addListener(() {
      final h = MediaQuery.sizeOf(context).height;
      _dim.value = (_scroll.offset / (h * 0.45)).clamp(0.0, 1.0);
    });
  }

  @override
  void dispose() {
    _scroll.dispose();
    _dim.dispose();
    super.dispose();
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_more == null) _loadMore();
  }

  Future<void> _loadMore() async {
    final s = SessionScope.of(context);
    try {
      final m = await filmMore(baseUrl: s.serverUrl, token: s.token!, id: _film.id);
      if (mounted) setState(() => _more = m);
    } catch (_) {}
  }

  Future<void> _playAt(double secs) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => PlayerPage(item: Playable.film(_film), resume: false, startAt: secs)));
    _reload();
  }

  void _openOther(Film f) {
    Navigator.of(context).push(MaterialPageRoute(builder: (_) => FilmPage(film: f, hero: 'like${f.id}')));
  }

  Future<void> _reload() async {
    try {
      final f = await SessionScope.of(context).film(_film.id);
      if (mounted) setState(() => _film = f);
    } catch (_) {}
  }

  Future<void> _play({required bool resume}) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => PlayerPage(item: Playable.film(_film), resume: resume)));
    _reload();
  }

  Future<void> _toggleWatched() async {
    await SessionScope.of(context).setWatched(_film.id, !_film.watched);
    _reload();
  }

  @override
  Widget build(BuildContext context) {
    final f = _film;
    final size = MediaQuery.sizeOf(context);
    final wide = size.width > 820;
    // TV: everything (poster, details, buttons) fits on the first screen.
    final tv = Device.isTv;
    final resume = f.positionSecs > 0 && !f.watched;
    final facts = [
      if (f.year != null) '${f.year}',
      if (f.runtimeMin != null) '${f.runtimeMin! ~/ 60 > 0 ? '${f.runtimeMin! ~/ 60} h ' : ''}${f.runtimeMin! % 60} min',
      if (f.rating != null && f.rating! > 0) '★ ${f.rating!.toStringAsFixed(1)}',
    ].join('   ·   ');

    final info = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        // The title as art when TMDB has it, else in letters.
        if (f.logoUrl != null)
          TitleArt(
            url: f.logoUrl!,
            title: f.title,
            maxWidth: tv ? 340 : (wide ? 460 : 300),
            height: tv ? 84 : (wide ? 140 : 96),
            style: TextStyle(fontSize: tv ? 34 : (wide ? 48 : 34), fontWeight: FontWeight.w700, letterSpacing: -1.2, height: 1.05),
          )
        else
          Text(f.title, maxLines: 2, overflow: TextOverflow.ellipsis,
              style: TextStyle(fontSize: tv ? 34 : (wide ? 48 : 34), fontWeight: FontWeight.w700, letterSpacing: -1.2, height: 1.05)),
        SizedBox(height: tv ? 8 : 12),
        if (tv && (facts.isNotEmpty || f.certification != null))
          Wrap(spacing: 14, crossAxisAlignment: WrapCrossAlignment.center, children: [
            if (f.certification != null) RatingBadge(f.certification!),
            if (facts.isNotEmpty) Text(facts, style: const TextStyle(color: Pal.quiet, fontSize: 15)),
          ]),
        // Phones and computers: the facts as small chips, like on Home.
        if (!tv)
          Wrap(spacing: 8, runSpacing: 6, children: [
            for (final m in [
              if (f.year != null) '${f.year}',
              if (f.certification != null && f.certification!.isNotEmpty) f.certification!,
              if (f.runtimeMin != null) '${f.runtimeMin! ~/ 60 > 0 ? '${f.runtimeMin! ~/ 60} h ' : ''}${f.runtimeMin! % 60} min',
              if (f.rating != null && f.rating! > 0) '★ ${f.rating!.toStringAsFixed(1)}',
              if (f.genres != null) ...f.genres!.split(', '),
            ])
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 3),
                decoration: BoxDecoration(color: const Color(0x26FFFFFF), borderRadius: BorderRadius.circular(6)),
                child: Text(m, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600, color: Color(0xFFE4E4EA))),
              ),
          ]),
        if (f.tagline != null && !tv) ...[
          const SizedBox(height: 20),
          Text(f.tagline!, style: const TextStyle(fontSize: 17, fontStyle: FontStyle.italic, color: Color(0xFFCFCFD6))),
        ],
        if (f.overview != null) ...[
          SizedBox(height: tv ? 12 : 14),
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 640),
            child: Text(f.overview!,
                maxLines: tv ? 4 : null,
                overflow: tv ? TextOverflow.ellipsis : null,
                style: TextStyle(fontSize: tv ? 14.5 : 16, height: 1.5, color: const Color(0xFFD5D5DB))),
          ),
        ],
        SizedBox(height: tv ? 20 : 28),
        // TV: back on the buttons = back at the top, the whole header in view.
        Focus(
          canRequestFocus: false,
          skipTraversal: true,
          onFocusChange: (has) {
            if (!has || !tv) return;
            WidgetsBinding.instance.addPostFrameCallback((_) {
              if (_scroll.hasClients && _scroll.offset > 0) {
                _scroll.animateTo(0, duration: const Duration(milliseconds: 280), curve: Curves.easeOutCubic);
              }
            });
          },
          child: Wrap(spacing: 12, runSpacing: 12, children: [
          FilledButton.icon(
            autofocus: true,
            onPressed: () => _play(resume: resume),
            icon: const Icon(Icons.play_arrow_rounded, size: 26),
            label: Text(resume ? 'Resume from ${_clock(f.positionSecs)}' : 'Play'),
          ),
          if (resume) OutlinedButton(onPressed: () => _play(resume: false), child: const Text('From the start')),
          OutlinedButton.icon(
            onPressed: _toggleWatched,
            icon: Icon(f.watched ? Icons.check_circle_rounded : Icons.check_circle_outline_rounded),
            label: Text(f.watched ? 'Watched' : 'Mark watched'),
          ),
          if (Downloads.supported) FilmDownloadButton(film: f),
          if (f.trailer != null)
            OutlinedButton.icon(
              onPressed: () => openTrailer(context, f.trailer!),
              icon: const Icon(Icons.smart_display_outlined),
              label: const Text('Trailer'),
            ),
          if (f.collectionId != null)
            OutlinedButton.icon(
              onPressed: () => Navigator.of(context).push(MaterialPageRoute(
                  builder: (_) => CollectionPage(id: f.collectionId!, name: f.collectionName ?? 'Collection'))),
              icon: const Icon(Icons.collections_bookmark_outlined),
              label: Text(f.collectionName ?? 'Collection', overflow: TextOverflow.ellipsis),
            ),
        ])),
      ],
    );

    return Scaffold(
      body: Backdrop(
        child: Stack(children: [
          if (f.backdropUrl != null)
            Positioned(
              top: 0,
              left: 0,
              right: 0,
              height: size.height * 0.92,
              child: ShaderMask(
                shaderCallback: (r) => const LinearGradient(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [Colors.white, Colors.transparent],
                  stops: [0.45, 1],
                ).createShader(r),
                blendMode: BlendMode.dstIn,
                child: Opacity(
                  opacity: tv ? 0.6 : 0.9,
                  child: netImage(f.backdropUrl!, width: screenImageWidth(context), fallback: const SizedBox.expand()),
                ),
              ),
            ),
          // Text stays readable on bright pictures (darker on the left and
          // below), and the picture fades away as the page scrolls.
          if (f.backdropUrl != null)
            const Positioned.fill(
              child: IgnorePointer(
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    gradient: LinearGradient(
                      begin: Alignment.centerLeft,
                      end: Alignment.centerRight,
                      colors: [Color(0xCC060607), Color(0x66060607), Color(0x22060607)],
                      stops: [0, 0.55, 1],
                    ),
                  ),
                ),
              ),
            ),
          if (f.backdropUrl != null)
            Positioned.fill(
              child: IgnorePointer(
                child: ValueListenableBuilder<double>(
                  valueListenable: _dim,
                  builder: (_, v, _) => ColoredBox(color: Color.fromRGBO(6, 6, 7, v * 0.85)),
                ),
              ),
            ),
          SafeArea(
            child: SingleChildScrollView(
              controller: _scroll,
              padding: EdgeInsets.fromLTRB(wide ? 56 : 22, tv ? 0 : 12, wide ? 56 : 22, 40),
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                // TV: the remote's Back button goes back; no button for it.
                if (!tv) Row(children: [
                  IconButton.filledTonal(
                    onPressed: () => Navigator.of(context).pop(),
                    style: IconButton.styleFrom(backgroundColor: Pal.glassHigh),
                    icon: const Icon(Icons.arrow_back_rounded, color: Colors.white),
                  ),
                  const Spacer(),
                  const CastButton(filled: true),
                ]),
                // The details sit low on the picture, as on Home; a TV keeps
                // the poster beside them.
                SizedBox(height: tv ? size.height * 0.12 : (wide ? size.height * 0.30 : size.height * 0.26)),
                Reveal(
                  index: 0,
                  child: wide && tv
                      ? Row(crossAxisAlignment: tv ? CrossAxisAlignment.center : CrossAxisAlignment.end, children: [
                          SizedBox(
                            // TV: as tall as the details beside it.
                            width: tv ? (size.height * 0.62 * 2 / 3).clamp(150.0, 300.0) : 240,
                            child: AspectRatio(
                              aspectRatio: 2 / 3,
                              child: Container(
                                decoration: BoxDecoration(
                                  borderRadius: BorderRadius.circular(20),
                                  boxShadow: const [BoxShadow(color: Colors.black87, blurRadius: 40, offset: Offset(0, 20))],
                                ),
                                child: ClipRRect(
                                  borderRadius: BorderRadius.circular(20),
                                  child: widget.hero != null && !Device.lite ? Hero(tag: widget.hero!, child: Poster(f)) : Poster(f),
                                ),
                              ),
                            ),
                          ),
                          SizedBox(width: tv ? 36 : 44),
                          Expanded(child: info),
                        ])
                      : info,
                ),
                ..._extras(wide),
              ]),
            ),
          ),
        ]),
      ),
    );
  }

  /// Below the details: chapters, the cast, and more like this.
  List<Widget> _extras(bool wide) {
    final m = _more;
    if (m == null) return const [];
    Widget heading(String t) => Padding(
          padding: const EdgeInsets.fromLTRB(0, 36, 0, 14),
          child: Text(t, style: TextStyle(fontSize: Device.isTv ? 18 : 21, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
        );
    return [
      if (m.chapters.isNotEmpty) ...[
        heading('Chapters'),
        SideRow(
          height: 64,
          pad: 0,
          gap: 10,
          itemCount: m.chapters.length,
          itemBuilder: (_, i) {
            final c = m.chapters[i];
            return Lift(
              grow: 1.03,
              radius: 16,
              onTap: () => _playAt(c.start),
              child: Container(
                width: 210,
                padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
                color: Pal.glass,
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisAlignment: MainAxisAlignment.center, children: [
                  Text('${i + 1}  ·  ${_clock(c.start)}', style: const TextStyle(color: Pal.quiet, fontSize: 12.5)),
                  Text(c.title ?? 'Chapter ${i + 1}', maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600)),
                ]),
              ),
            );
          },
        ),
      ],
      if (m.cast.isNotEmpty) ...[
        heading('Cast'),
        SideRow(
          height: 170,
          pad: 0,
          gap: 16,
          itemCount: m.cast.length,
          itemBuilder: (_, i) => CastCard(person: m.cast[i]),
        ),
      ],
      if (m.similar.isNotEmpty) ...[
        heading('More like this'),
        SideRow(
          height: (Device.isTv ? 128 : 140) * 1.5 + 50,
          pad: 0,
          itemCount: m.similar.length,
          itemBuilder: (_, i) {
            final f = m.similar[i];
            return PosterCard(film: f, width: Device.isTv ? 128 : 140, hero: 'like${f.id}', onTap: () => _openOther(f));
          },
        ),
      ],
    ];
  }
}

/// A round photo with the name and the part they play.
class CastCard extends StatelessWidget {
  final CastInfo person;
  const CastCard({required this.person, super.key});

  @override
  Widget build(BuildContext context) {
    final initials = person.name.split(' ').where((w) => w.isNotEmpty).take(2).map((w) => w[0]).join();
    final face = Container(
      color: Pal.glassHigh,
      alignment: Alignment.center,
      child: Text(initials, style: const TextStyle(fontSize: 22, fontWeight: FontWeight.w600, color: Pal.quiet)),
    );
    return SizedBox(
      width: 104,
      child: Column(children: [
        Focus(
          // Not something to press, but the remote may stop here to read.
          child: ClipOval(
            child: SizedBox(
              width: 96,
              height: 96,
              child: person.photoUrl == null ? face : netImage(person.photoUrl!, width: 240, fallback: face),
            ),
          ),
        ),
        const SizedBox(height: 8),
        Text(person.name, maxLines: 1, overflow: TextOverflow.ellipsis, textAlign: TextAlign.center, style: const TextStyle(fontSize: 13.5, fontWeight: FontWeight.w600)),
        if (person.character != null)
          Text(person.character!, maxLines: 2, overflow: TextOverflow.ellipsis, textAlign: TextAlign.center, style: const TextStyle(fontSize: 12, color: Pal.quiet)),
      ]),
    );
  }
}

String _clock(double secs) {
  final d = Duration(seconds: secs.round());
  final h = d.inHours;
  final m = d.inMinutes % 60;
  final s = d.inSeconds % 60;
  return h > 0 ? '$h:${m.toString().padLeft(2, '0')}:${s.toString().padLeft(2, '0')}' : '$m:${s.toString().padLeft(2, '0')}';
}

/// Shown while a page waits for the server.
class StoneLoader extends StatelessWidget {
  const StoneLoader({super.key});
  @override
  Widget build(BuildContext context) => const Center(child: PalantirStone(size: 90));
}
