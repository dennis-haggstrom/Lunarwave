import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../cast.dart';
import '../device.dart';
import '../film_facts.dart';
import '../languages.dart';

import '../rust/api/palantiri.dart';
import '../plain.dart';
import '../session.dart';
import 'collection_page.dart';
import '../downloads.dart';
import '../mine.dart';
import 'downloads_ui.dart';
import 'look_button.dart';
import 'new_version.dart';
import 'player.dart';
import 'backdrop.dart';
import 'screen_scale.dart';
import 'server_parts.dart' show sizeText;
import 'wave.dart';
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
  bool _asked = false;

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
    if (!_asked) {
      _asked = true;
      _loadFile();
    }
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
    final facts = [
      if (f.year != null) '${f.year}',
      if (f.certification != null && f.certification!.isNotEmpty) f.certification!,
      if (f.runtimeMin != null) '${f.runtimeMin! ~/ 60 > 0 ? '${f.runtimeMin! ~/ 60} h ' : ''}${f.runtimeMin! % 60} min',
      if (f.rating != null && f.rating! > 0) '★ ${f.rating!.toStringAsFixed(1)}',
      if (f.genres != null) ...f.genres!.split(', ').map(genreName),
    ];
    final phone = !wide && !tv;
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
            style: TextStyle(fontFamily: 'Outfit', fontSize: tv ? 34 : (wide ? 48 : 34), fontWeight: FontWeight.w600, letterSpacing: -1.2, height: 1.05),
          )
        else
          Text(f.title, maxLines: tv ? 2 : (wide ? 3 : 4), overflow: TextOverflow.ellipsis,
              textScaler: MediaQuery.textScalerOf(context).clamp(maxScaleFactor: 1.15),
              style: TextStyle(fontFamily: 'Outfit', fontSize: tv ? 34 : (wide ? 48 : 34), fontWeight: FontWeight.w600, letterSpacing: -1.2, height: 1.05)),
        SizedBox(height: tv ? 8 : 12),
        // The facts as small chips, like on Home; one line on a phone.
        if (phone) FactsLine(facts) else Wrap(spacing: 8, runSpacing: 6, children: [
            for (final m in facts)
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 11, vertical: 4),
                decoration: BoxDecoration(color: const Color(0x26FFFFFF), borderRadius: BorderRadius.circular(20)),
                child: Text(m, style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600, color: Color(0xFFE4E4EA))),
              ),
          ]),
        // What the picture and sound are; it comes a moment later.
        AnimatedSize(
          duration: const Duration(milliseconds: 220),
          curve: Curves.easeOutCubic,
          alignment: Alignment.topLeft,
          child: (_file?.badges ?? const []).isEmpty
              ? const SizedBox.shrink()
              : Padding(
                  padding: EdgeInsets.only(top: tv ? 8 : 10),
                  child: Wrap(spacing: 8, runSpacing: 6, children: [for (final b in _file!.badges) FormatBadge(b)]),
                ),
        ),
        if (phone) ..._phoneButtons(f, resume),
        // Whether Play gives the newly converted file, or where that is.
        FilmVersion(id: f.id, onChanged: _otherFile),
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
        // How far it has been watched.
        if (resume && wide && !tv && (f.durationSecs ?? 0) > f.positionSecs) ...[
          const SizedBox(height: 16),
          Row(mainAxisSize: MainAxisSize.min, children: [
            SeenRing(watchedPart(f), size: 24),
            const SizedBox(width: 12),
            Text(tr('{0} min left', [((f.durationSecs! - f.positionSecs) / 60).ceil()]), style: const TextStyle(color: Pal.soft, fontSize: 14.5, fontWeight: FontWeight.w500)),
          ]),
        ],
        if (!phone) SizedBox(height: tv ? 20 : 28),
        // TV: back on the buttons = back at the top, the whole header in view.
        if (!phone) Focus(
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
              onPressed: () => _openCollection(f),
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
              height: (size.height * 0.92).floorToDouble(),
              child: ShaderMask(
                shaderCallback: (r) => const SoftFade(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [Colors.white, Colors.transparent],
                  stops: [0.45, 1],
                ).createShader(r),
                blendMode: BlendMode.dstIn,
                child: Opacity(
                  opacity: tv ? 0.6 : 0.9,
                  child: WideArt(child: netImage(f.backdropUrl!, width: screenImageWidth(context), fallback: const SizedBox.expand())),
                ),
              ),
            ),
          // Text stays readable on bright pictures (darker on the left and
          // below), and the picture fades away as the page scrolls.
          if (f.backdropUrl != null)
            const Positioned.fill(
              child: IgnorePointer(
                child: DecoratedBox(
                  decoration: FadeBox(
                    gradient: SoftFade(
                      begin: Alignment.centerLeft,
                      end: Alignment.centerRight,
                      colors: [Color(0xCC08090D), Color(0x6608090D), Color(0x2208090D)],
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
                  builder: (_, v, _) => ColoredBox(color: Color.fromRGBO(8, 9, 13, v * 0.85)),
                ),
              ),
            ),
          if (!tv) ArtTint(f.backdropUrl ?? f.posterUrl),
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
                // TV: everything on one screen, the cast beside the details
                // and more like this below them. Elsewhere the picture gets
                // the top of the page, and the boxes come below.
                SizedBox(height: tv ? size.height * 0.06 : size.height * (context.low ? 0.02 : wide ? 0.24 : 0.26)),
                Reveal(
                  index: 0,
                  child: tv && wide && (_more?.cast.isNotEmpty ?? false)
                      ? Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
                          Expanded(flex: 6, child: info),
                          const SizedBox(width: 28),
                          Expanded(flex: 4, child: _castGrid()),
                        ])
                      : info,
                ),
                if (!tv) ..._boxes(wide),
                ..._extras(wide),
              ]),
            ),
          ),
        ]),
      ),
    );
  }

  void _openCollection(Film f) => Navigator.of(context).push(MaterialPageRoute<void>(
      builder: (_) => CollectionPage(id: f.collectionId!, name: f.collectionName ?? tr('Collection'))));

  /// Phones: Play across the page and the rest as round buttons under it, so
  /// they are there without scrolling.
  List<Widget> _phoneButtons(Film f, bool resume) {
    const look = ButtonLook.round;
    final trailer = f.trailer;
    // Where nothing can be downloaded, the trailer gets that place.
    final trailerInRow = !Downloads.supported && trailer != null;
    return [
      const SizedBox(height: 20),
      ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 460),
        child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          FilledButton.icon(
            style: FilledButton.styleFrom(minimumSize: const Size(0, 54)),
            onPressed: () => _play(resume: resume),
            icon: const Icon(Icons.play_arrow_rounded, size: 26),
            label: Text(resume ? tr('Resume from {0}', [_clock(f.positionSecs)]) : tr('Play')),
          ),
          if (resume && (f.durationSecs ?? 0) > f.positionSecs) ...[
            const SizedBox(height: 14),
            Row(children: [
              Expanded(
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(4),
                  child: LinearProgressIndicator(value: watchedPart(f), minHeight: 4, color: Colors.white, backgroundColor: const Color(0x33FFFFFF)),
                ),
              ),
              const SizedBox(width: 12),
              Text(tr('{0} min left', [((f.durationSecs! - f.positionSecs) / 60).ceil()]), style: const TextStyle(color: Pal.soft, fontSize: 13, fontWeight: FontWeight.w500)),
            ]),
          ],
          const SizedBox(height: 16),
          Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
            MyListButton(kind: 'movie', id: f.id, look: look),
            LookButton(
              look: look,
              on: f.watched,
              icon: Icons.check_rounded,
              label: f.watched ? tr('Watched') : tr('Mark watched'),
              short: tr('Watched'),
              onPressed: _toggleWatched,
            ),
            if (Downloads.supported) FilmDownloadButton(film: f, look: look),
            if (trailerInRow) LookButton(look: look, icon: Icons.smart_display_outlined, label: tr('Trailer'), onPressed: () => openTrailer(context, trailer)),
            ThumbButton(kind: 'movie', id: f.id, look: look),
            LookButton(
              look: look,
              icon: Icons.more_horiz_rounded,
              label: tr('More'),
              onPressed: () => showMoreSheet(context, f.title, [
                if (resume) (Icons.replay_rounded, tr('From the start'), () => _play(resume: false)),
                if (trailer != null && !trailerInRow) (Icons.smart_display_outlined, tr('Trailer'), () => openTrailer(context, trailer)),
                if (f.collectionId != null) (Icons.collections_bookmark_outlined, f.collectionName ?? tr('Collection'), () => _openCollection(f)),
                (
                  Mine.instance.rating('movie', f.id) == -1 ? Icons.thumb_down_rounded : Icons.thumb_down_outlined,
                  tr('Not for me'),
                  () => Mine.instance.rate(SessionScope.read(context), 'movie', f.id, -1),
                ),
              ]),
            ),
          ]),
        ]),
      ),
    ];
  }

  /// What the file on the server is; null while asking.
  ({int height, int width, bool hdr, bool dolby, int bytes, List<String> badges})? _file;
  List<AudioInfo> _sounds = const [];
  List<SubtitleInfo> _subs = const [];

  /// The film's file is not the one it was when the page opened.
  void _otherFile() {
    FilmFacts.forget(MediaKind.movie, _film.id);
    _loadFile();
    _loadFilm();
  }

  Future<void> _loadFile() async {
    final s = SessionScope.read(context);
    if (s.token == null) return;
    // Each on its own: the server looks into the file for them, which can
    // take a moment for a film nobody opened before.
    unawaited(FilmFacts.file(s, MediaKind.movie, _film.id).then((v) {
      if (mounted && v != null) setState(() => _file = v);
    }));
    // The boxes with the rest are not on TVs.
    if (Device.isTv) return;
    unawaited(audioStreams(baseUrl: s.serverUrl, token: s.token!, kind: MediaKind.movie, id: _film.id).then((v) {
      if (mounted) setState(() => _sounds = v);
    }, onError: (_) {}));
    unawaited(subtitles(baseUrl: s.serverUrl, token: s.token!, kind: MediaKind.movie, id: _film.id).then((v) {
      if (mounted) setState(() => _subs = v);
    }, onError: (_) {}));
  }

  /// Phones and computers: the cast, and what is on the server.
  List<Widget> _boxes(bool wide) {
    final cast = _more?.cast ?? const <CastInfo>[];
    final facts = _serverFacts();
    Widget box(String title, Widget child) => Container(
          width: double.infinity,
          padding: EdgeInsets.all(wide ? 28 : 22),
          decoration: BoxDecoration(color: const Color(0xE612141D), borderRadius: BorderRadius.circular(30)),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(title, style: const TextStyle(fontFamily: 'Outfit', fontSize: 21, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
            const SizedBox(height: 18),
            child,
          ]),
        );
    final people = cast.isEmpty
        ? null
        : !wide
            // Phones: the faces in a row to swipe through.
            ? Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(tr('Cast'), style: const TextStyle(fontFamily: 'Outfit', fontSize: 21, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
                const SizedBox(height: 10),
                SideRow(height: 104 + 66 * math.max(1, context.textGrowth), pad: 0, gap: 12, itemCount: cast.length, itemBuilder: (_, i) => CastCard(person: cast[i])),
              ])
            : box(tr('Cast'), _castBox(cast, wide));
    final server = facts.isEmpty
        ? null
        : box(
            tr('On your server'),
            Column(children: [
              for (final (i, (name, value)) in facts.indexed)
                Padding(
                  padding: EdgeInsets.only(top: i == 0 ? 0 : 11),
                  child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Text(name, style: const TextStyle(color: Pal.quiet, fontSize: 15)),
                    const SizedBox(width: 24),
                    Expanded(child: Text(value, textAlign: TextAlign.right, style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600))),
                  ]),
                ),
            ]),
          );
    if (people == null && server == null) return const [];
    return [
      SizedBox(height: wide ? 56 : 36),
      if (wide && people != null && server != null)
        Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Expanded(flex: 3, child: people),
          const SizedBox(width: 20),
          Expanded(flex: 2, child: server),
        ])
      else ...[
        ?people,
        if (people != null && server != null) const SizedBox(height: 14),
        if (server != null) wide ? SizedBox(width: 460, child: server) : server,
      ],
    ];
  }

  Widget _castBox(List<CastInfo> cast, bool wide) => LayoutBuilder(builder: (context, c) {
        final columns = (c.maxWidth / 230).floor().clamp(1, 4);
        final w = (c.maxWidth - (columns - 1) * 20) / columns;
        return Wrap(spacing: 20, runSpacing: 16, children: [
          for (final p in cast.take(wide ? columns * 3 : 6))
            SizedBox(
              width: w,
              child: Row(children: [
                ClipOval(
                  child: SizedBox(
                    width: 54,
                    height: 54,
                    child: p.photoUrl == null
                        ? Container(
                            color: Pal.panelHigh,
                            alignment: Alignment.center,
                            child: Text(p.name.isEmpty ? '' : p.name[0], style: const TextStyle(fontWeight: FontWeight.w600, color: Pal.soft)),
                          )
                        : netImage(p.photoUrl!, width: 200, fallback: Container(color: Pal.panelHigh)),
                  ),
                ),
                const SizedBox(width: 14),
                Expanded(
                  child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                    Text(p.name, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600)),
                    if (p.character != null)
                      Text(p.character!, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 13.5, color: Pal.quiet)),
                  ]),
                ),
              ]),
            ),
        ]);
      });

  List<(String, String)> _serverFacts() {
    final f = _file;
    String sound(AudioInfo a) {
      final ch = a.channels;
      return [
        trackLanguage(a.language),
        if (ch != null) ch >= 8 ? '7.1' : (ch >= 6 ? '5.1' : (ch == 2 ? 'stereo' : (ch == 1 ? 'mono' : '$ch ch'))),
      ].join(' ');
    }

    final langs = {for (final s in _subs) trackLanguage(s.language)};
    return [
      if (f != null && f.height > 0)
        (
          tr('Picture'),
          [
            // By the width too: a wide film in 4K is not 2160 lines high.
            f.width > 3000 || f.height > 1600 ? '4K' : (f.width > 1700 || f.height > 900 ? '1080p' : (f.width > 1100 || f.height > 600 ? '720p' : '${f.height}p')),
            if (f.dolby) 'Dolby Vision' else if (f.hdr) 'HDR',
          ].join(' '),
        ),
      if (_sounds.isNotEmpty) (tr('Sound'), {for (final a in _sounds) sound(a)}.take(4).join(', ')),
      if (langs.isNotEmpty) (tr('Subtitles'), langs.take(5).join(', ')),
      if (f != null && f.bytes > 0) (tr('Size'), sizeText(f.bytes)),
    ];
  }

  /// The cast in a small grid beside the details (TV).
  Widget _castGrid() {
    final cast = _more!.cast.take(6).toList();
    const face = 52.0;
    return ExcludeFocus(
      // The remote goes from the buttons straight down to more like this.
      excluding: true,
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Text(tr('Cast'), style: TextStyle(fontFamily: 'Outfit', fontSize: 16, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
        SizedBox(height: 8),
        Wrap(spacing: 10, runSpacing: 8, children: [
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
                    style: TextStyle(fontSize: 11.5, fontWeight: FontWeight.w600)),
                if (p.character != null)
                  Text(p.character!, maxLines: 1, overflow: TextOverflow.ellipsis, textAlign: TextAlign.center,
                      style: TextStyle(fontSize: 10.5, color: Pal.quiet)),
              ]),
            ),
        ]),
      ]),
    );
  }

  /// Below: chapters, and more like this.
  List<Widget> _extras(bool wide) {
    final m = _more;
    if (m == null) return const [];
    Widget heading(String t) => Padding(
          padding: wide ? EdgeInsets.fromLTRB(0, Device.isTv ? 14 : 28, 0, Device.isTv ? 8 : 12) : const EdgeInsets.fromLTRB(0, 36, 0, 14),
          child: Text(t, style: TextStyle(fontFamily: 'Outfit', fontSize: Device.isTv ? 18 : 21, fontWeight: FontWeight.w600, letterSpacing: -0.3)),
        );
    final similar = <Widget>[
      if (m.similar.isNotEmpty) ...[
        heading(tr('More like this')),
        SideRow(
          height: (Device.isTv ? 104 : 128) * 1.5 + posterText(context) - 4,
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
                color: const Color(0xE612141D),
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisAlignment: MainAxisAlignment.center, children: [
                  Text('${i + 1}  ·  ${_clock(c.start)}', style: const TextStyle(color: Pal.quiet, fontSize: 12.5)),
                  Text(c.title ?? tr('Chapter {0}', [i + 1]), maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600)),
                ]),
              ),
            );
          },
        ),
      ],
      if (m.similar.isNotEmpty && !wide) ...[
        heading(tr('More like this')),
        SideRow(
          height: (Device.isTv ? 128 : 140) * 1.5 + posterText(context),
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
      child: Text(initials, style: const TextStyle(fontFamily: 'Outfit', fontSize: 22, fontWeight: FontWeight.w600, color: Pal.quiet)),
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

