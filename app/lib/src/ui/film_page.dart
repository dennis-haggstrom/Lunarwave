import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../cast.dart';
import '../device.dart';

import '../rust/api/palantiri.dart';
import '../plain.dart';
import '../session.dart';
import 'collection_page.dart';
import '../downloads.dart';
import '../mine.dart';
import 'downloads_ui.dart';
import 'player.dart';
import 'stone.dart';
import 'theme.dart';
import 'widgets.dart';
import '../words.dart';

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
    WarmPlayer.warm();
    _scroll.addListener(() {
      final h = MediaQuery.sizeOf(context).height;
      _dim.value = (_scroll.offset / (h * 0.45)).clamp(0.0, 1.0);
    });
  }

  @override
  void dispose() {
    _load?.cancel();
    if (Device.isTv) WarmPlayer.unload();
    _scroll.dispose();
    _dim.dispose();
    super.dispose();
  }

  Timer? _load;

  /// Opens the film in the background, once the page has settled (or the
  /// player it came back from has closed), so Play starts at once.
  void _loadFilm({int ms = 500}) {
    _load?.cancel();
    _load = Timer(Duration(milliseconds: ms), () {
      if (mounted && (ModalRoute.of(context)?.isCurrent ?? false)) WarmPlayer.load(SessionScope.read(context), Playable.film(_film));
    });
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_more == null) _loadMore();
    if (_load == null) _loadFilm();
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
      if (!mounted) return;
      setState(() => _film = f);
      _loadFilm(ms: 1500);
    } catch (_) {}
  }

  Future<void> _play({required bool resume}) async {
    await Navigator.of(context).push(MaterialPageRoute(builder: (_) => PlayerPage(item: Playable.film(_film), resume: resume)));
    _reload();
  }

  Future<void> _toggleWatched() async {
    await orSay(context, () => SessionScope.of(context).setWatched(_film.id, !_film.watched));
    if (mounted) _reload();
  }

  @override
  Widget build(BuildContext context) {
    final f = _film;
    final size = MediaQuery.sizeOf(context);
    final wide = size.width > 820;
    // TV: everything (poster, details, buttons) fits on the first screen.
    final tv = Device.isTv;
    // A watched film being seen again resumes too (finishing sets it back to 0).
    final resume = f.positionSecs > 0;
    final info = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        // The title as art when TMDB has it, else in letters.
        if (f.logoUrl != null)
          TitleArt(
            url: f.logoUrl!,
            title: f.title,
            maxWidth: tv ? 340 : (wide ? 460 : 300),
            height: tv ? 64 : (wide ? 120 : 96),
            style: TextStyle(fontSize: tv ? 34 : (wide ? 48 : 34), fontWeight: FontWeight.w700, letterSpacing: -1.2, height: 1.05),
          )
        else
          Text(f.title, maxLines: 2, overflow: TextOverflow.ellipsis,
              style: TextStyle(fontSize: tv ? 34 : (wide ? 48 : 34), fontWeight: FontWeight.w700, letterSpacing: -1.2, height: 1.05)),
        SizedBox(height: tv ? 8 : 12),
        // The facts as small chips, like on Home.
        Wrap(spacing: 8, runSpacing: 6, children: [
            for (final m in [
              if (f.year != null) '${f.year}',
              if (f.certification != null && f.certification!.isNotEmpty) f.certification!,
              if (f.runtimeMin != null) '${f.runtimeMin! ~/ 60 > 0 ? '${f.runtimeMin! ~/ 60} h ' : ''}${f.runtimeMin! % 60} min',
              if (f.rating != null && f.rating! > 0) '★ ${f.rating!.toStringAsFixed(1)}',
              if (f.genres != null) ...f.genres!.split(', ').map(genreName),
            ])
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 3),
                decoration: BoxDecoration(color: const Color(0x26FFFFFF), borderRadius: BorderRadius.circular(6)),
                child: Text(m, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600, color: Color(0xFFE4E4EA))),
              ),
          ]),
        if (f.tagline != null && !wide) ...[
          const SizedBox(height: 20),
          Text(f.tagline!, style: const TextStyle(fontSize: 17, fontStyle: FontStyle.italic, color: Color(0xFFCFCFD6))),
        ],
        if (f.overview != null) ...[
          SizedBox(height: tv ? 12 : 14),
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 640),
            child: Text(f.overview!,
                maxLines: tv ? 3 : (wide ? 4 : null),
                overflow: wide ? TextOverflow.ellipsis : null,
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
          child: Wrap(crossAxisAlignment: WrapCrossAlignment.center, spacing: 12, runSpacing: 12, children: [
          FilledButton.icon(
            autofocus: true,
            onPressed: () => _play(resume: resume),
            icon: const Icon(Icons.play_arrow_rounded, size: 26),
            label: Text(resume ? tr('Resume from {0}', [_clock(f.positionSecs)]) : tr('Play')),
          ),
          if (resume) OutlinedButton(onPressed: () => _play(resume: false), child: Text(tr('From the start'))),
          OutlinedButton.icon(
            onPressed: _toggleWatched,
            icon: Icon(f.watched ? Icons.check_circle_rounded : Icons.check_circle_outline_rounded),
            label: Text(f.watched ? tr('Watched') : tr('Mark watched')),
          ),
          MyListButton(kind: 'movie', id: f.id),
          Thumbs(kind: 'movie', id: f.id),
          if (Downloads.supported) FilmDownloadButton(film: f),
          if (f.trailer != null)
            OutlinedButton.icon(
              onPressed: () => openTrailer(context, f.trailer!),
              icon: const Icon(Icons.smart_display_outlined),
              label: Text(tr('Trailer')),
            ),
          if (f.collectionId != null)
            OutlinedButton.icon(
              onPressed: () => Navigator.of(context).push(MaterialPageRoute(
                  builder: (_) => CollectionPage(id: f.collectionId!, name: f.collectionName ?? tr('Collection')))),
              icon: const Icon(Icons.collections_bookmark_outlined),
              label: Text(f.collectionName ?? tr('Collection'), overflow: TextOverflow.ellipsis),
            ),
        ])),
      ],
    );

    return Scaffold(
      body: Backdrop(
        child: Stack(fit: StackFit.expand, children: [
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
                    tooltip: tr('Back'),
                    onPressed: () => Navigator.of(context).pop(),
                    style: IconButton.styleFrom(backgroundColor: Pal.glassHigh),
                    icon: const Icon(Icons.arrow_back_rounded, color: Colors.white),
                  ),
                  const Spacer(),
                  const CastButton(filled: true),
                ]),
                // TV and wide windows: everything on one screen, the cast
                // beside the details and more like this below them.
                SizedBox(height: tv ? size.height * 0.06 : (wide ? (size.height * 0.12).clamp(24.0, 140.0) : size.height * 0.26)),
                Reveal(
                  index: 0,
                  child: wide && !_castBelow(size, tv) && (_more?.cast.isNotEmpty ?? false)
                      ? Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
                          Expanded(flex: 6, child: info),
                          SizedBox(width: tv ? 28 : 40),
                          Expanded(flex: 4, child: _castGrid(tv)),
                        ])
                      : info,
                ),
                ..._extras(wide, castBelow: _castBelow(size, tv)),
              ]),
            ),
          ),
        ]),
      ),
    );
  }

  /// A tall window (a big monitor) has room for the cast in its own row
  /// at the bottom, with bigger photos, instead of beside the details.
  bool _castBelow(Size size, bool tv) => !tv && size.width >= 900 && size.height >= 1180;

  /// The cast in a small grid beside the details (TV and wide windows).
  Widget _castGrid(bool tv) {
    final cast = _more!.cast.take(tv ? 6 : 8).toList();
    final face = tv ? 52.0 : 68.0;
    return ExcludeFocus(
      // The remote goes from the buttons straight down to more like this.
      excluding: tv,
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Text(tr('Cast'), style: TextStyle(fontSize: tv ? 16 : 19, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
        SizedBox(height: tv ? 8 : 12),
        Wrap(spacing: tv ? 10 : 14, runSpacing: tv ? 8 : 14, children: [
          for (final p in cast)
            SizedBox(
              width: face + 26,
              child: Column(children: [
                ClipOval(
                  child: SizedBox(
                    width: face,
                    height: face,
                    child: p.photoUrl == null
                        ? Container(color: Pal.glassHigh)
                        : netImage(p.photoUrl!, width: 200, fallback: Container(color: Pal.glassHigh)),
                  ),
                ),
                const SizedBox(height: 5),
                Text(p.name, maxLines: 1, overflow: TextOverflow.ellipsis, textAlign: TextAlign.center,
                    style: TextStyle(fontSize: tv ? 11.5 : 12.5, fontWeight: FontWeight.w600)),
                if (p.character != null)
                  Text(p.character!, maxLines: 1, overflow: TextOverflow.ellipsis, textAlign: TextAlign.center,
                      style: TextStyle(fontSize: tv ? 10.5 : 11.5, color: Pal.quiet)),
              ]),
            ),
        ]),
      ]),
    );
  }

  /// Below the details: chapters, the cast, and more like this.
  List<Widget> _extras(bool wide, {bool castBelow = false}) {
    final m = _more;
    if (m == null) return const [];
    Widget heading(String t) => Padding(
          padding: wide ? EdgeInsets.fromLTRB(0, Device.isTv ? 14 : 28, 0, Device.isTv ? 8 : 12) : const EdgeInsets.fromLTRB(0, 36, 0, 14),
          child: Text(t, style: TextStyle(fontSize: Device.isTv ? 18 : 21, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
        );
    final castInline = wide && !castBelow && m.cast.isNotEmpty;
    final similar = <Widget>[
      if (m.similar.isNotEmpty) ...[
        heading(tr('More like this')),
        SideRow(
          height: (Device.isTv ? 104 : 128) * 1.5 + 46,
          pad: 0,
          itemCount: m.similar.length,
          itemBuilder: (_, i) {
            final f = m.similar[i];
            return PosterCard(film: f, width: Device.isTv ? 104 : 128, hero: 'like${f.id}', onTap: () => _openOther(f));
          },
        ),
      ],
    ];
    return [
      if (wide) ...similar,
      if (m.chapters.isNotEmpty) ...[
        heading(tr('Chapters')),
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
                  Text(c.title ?? tr('Chapter {0}', [i + 1]), maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600)),
                ]),
              ),
            );
          },
        ),
      ],
      if (m.cast.isNotEmpty && !castInline) ...[
        heading(tr('Cast')),
        SideRow(
          height: 170,
          pad: 0,
          gap: 16,
          itemCount: m.cast.length,
          itemBuilder: (_, i) => CastCard(person: m.cast[i]),
        ),
      ],
      if (m.similar.isNotEmpty && !wide) ...[
        heading(tr('More like this')),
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
